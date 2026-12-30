//
// Copyright (c) 2023 ZettaScale Technology
//
// This program and the accompanying materials are made available under the
// terms of the Eclipse Public License 2.0 which is available at
// http://www.eclipse.org/legal/epl-2.0, or the Apache License, Version 2.0
// which is available at https://www.apache.org/licenses/LICENSE-2.0.
//
// SPDX-License-Identifier: EPL-2.0 OR Apache-2.0
//
// Contributors:
//   ZettaScale Zenoh Team, <zenoh@zettascale.tech>
//

//! To manage groups and group memberships
use std::{
    cmp::min,
    collections::HashMap,
    convert::TryInto,
    fmt,
    sync::Arc,
    time::{Duration, Instant},
};

use bincode::Options;
use flume::{Receiver, Sender};
use futures::{prelude::*, select};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use zenoh::{
    bytes::ZBytes,
    internal::{bail, Condition, TaskController},
    key_expr::{keyexpr, KeyExpr, OwnedKeyExpr},
    pubsub::Publisher,
    qos::Priority,
    Error as ZError, Result as ZResult, Session,
};

const GROUP_PREFIX: &str = "zenoh/ext/net/group";
const EVENT_POSTFIX: &str = "evt";
const VIEW_REFRESH_LEASE_RATIO: f32 = 0.75f32;
const DEFAULT_LEASE: Duration = Duration::from_secs(18);
const DEFAULT_PRIORITY: Priority = Priority::DataHigh;
const MAX_GROUP_PAYLOAD_BYTES: usize = 64 * 1024;
const MAX_REMOTE_MEMBERS: usize = 1024;
const MAX_MEMBER_ID_LEN: usize = 1024;
const MAX_MEMBER_INFO_LEN: usize = 4 * 1024;
const MAX_REMOTE_LEASE: Duration = Duration::from_secs(3600);

/// Deserialize a wire-compatible `bincode` payload while strictly bounding
/// allocation/read limits to the received payload size (and `MAX_GROUP_PAYLOAD_BYTES`).
fn deserialize_group_payload<T: serde::de::DeserializeOwned>(
    payload: &ZBytes,
) -> bincode::Result<T> {
    let payload_len = payload.len();
    if payload_len > MAX_GROUP_PAYLOAD_BYTES {
        return Err(Box::new(bincode::ErrorKind::SizeLimit));
    }
    let bytes = payload.to_bytes();
    let limit = min(bytes.len(), MAX_GROUP_PAYLOAD_BYTES) as u64;
    bincode::DefaultOptions::new()
        .with_fixint_encoding()
        .allow_trailing_bytes()
        .with_limit(limit)
        .deserialize_from(bytes.as_ref())
}

fn compute_member_expiry(now: Instant, lease: Duration, max_lease: Duration) -> Instant {
    let clamped_lease = lease.min(max_lease);
    now.checked_add(clamped_lease).unwrap_or(now)
}

fn validate_remote_mid(mid: &OwnedKeyExpr) -> bool {
    !mid.is_wild() && mid.len() <= MAX_MEMBER_ID_LEN
}

fn sanitize_remote_member(mut member: Member, max_lease: Duration) -> Option<Member> {
    if !validate_remote_mid(&member.mid) {
        return None;
    }
    if member
        .info
        .as_ref()
        .is_some_and(|info| info.len() > MAX_MEMBER_INFO_LEN)
    {
        return None;
    }
    member.lease = member.lease.min(max_lease);
    Some(member)
}

fn sweep_expired_members(
    members: &mut HashMap<OwnedKeyExpr, (Member, Instant)>,
    now: Instant,
) -> Vec<OwnedKeyExpr> {
    let expired: Vec<OwnedKeyExpr> = members
        .iter()
        .filter(|(_, (_, expiry))| *expiry < now)
        .map(|(mid, _)| mid.clone())
        .collect();
    for mid in &expired {
        members.remove(mid);
    }
    expired
}

enum UpsertMemberResult {
    Accepted {
        member: Member,
        expired: Vec<OwnedKeyExpr>,
    },
    RejectedInvalid,
    RejectedCapacity {
        expired: Vec<OwnedKeyExpr>,
    },
}

fn upsert_remote_member(
    members: &mut HashMap<OwnedKeyExpr, (Member, Instant)>,
    member: Member,
    now: Instant,
    max_members: usize,
    max_lease: Duration,
) -> UpsertMemberResult {
    let Some(member) = sanitize_remote_member(member, max_lease) else {
        return UpsertMemberResult::RejectedInvalid;
    };
    let mut expired = Vec::new();
    if !members.contains_key(&member.mid) && members.len() >= max_members {
        expired = sweep_expired_members(members, now);
        if members.len() >= max_members {
            return UpsertMemberResult::RejectedCapacity { expired };
        }
    }
    let expiry = compute_member_expiry(now, member.lease, max_lease);
    members.insert(member.mid.clone(), (member.clone(), expiry));
    UpsertMemberResult::Accepted { member, expired }
}

#[zenoh_macros::unstable]
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct JoinEvent {
    pub member: Member,
}

#[zenoh_macros::unstable]
#[derive(Serialize, Deserialize, Debug)]
pub struct LeaseExpiredEvent {
    pub mid: OwnedKeyExpr,
}

#[zenoh_macros::unstable]
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct LeaveEvent {
    pub mid: OwnedKeyExpr,
}

#[zenoh_macros::unstable]
#[derive(Serialize, Deserialize, Debug)]
pub struct NewLeaderEvent {
    pub mid: OwnedKeyExpr,
}

#[zenoh_macros::unstable]
#[derive(Serialize, Deserialize, Debug)]
struct KeepAliveEvent {
    pub mid: OwnedKeyExpr,
}

#[zenoh_macros::unstable]
#[derive(Serialize, Deserialize, Debug)]
enum GroupNetEvent {
    Join(JoinEvent),
    Leave(LeaveEvent),
    KeepAlive(KeepAliveEvent),
}

/// Events exposed to the user to be informed for relevant changes in the group.
#[zenoh_macros::unstable]
#[derive(Serialize, Deserialize, Debug)]
pub enum GroupEvent {
    Join(JoinEvent),
    Leave(LeaveEvent),
    LeaseExpired(LeaseExpiredEvent),
    NewLeader(NewLeaderEvent),
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[zenoh_macros::unstable]
pub enum MemberLiveliness {
    Auto,
    Manual,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[zenoh_macros::unstable]
pub struct Member {
    mid: OwnedKeyExpr,
    info: Option<String>,
    liveliness: MemberLiveliness,
    lease: Duration,
    refresh_ratio: f32,
    #[serde(skip)]
    priority: Priority,
}

impl Member {
    pub fn new<T>(mid: T) -> ZResult<Member>
    where
        T: TryInto<OwnedKeyExpr> + Send,
        <T as TryInto<OwnedKeyExpr>>::Error: Into<ZError>,
    {
        let mid: OwnedKeyExpr = mid.try_into().map_err(|e| e.into())?;
        if mid.is_wild() {
            bail!("Member ID is not allowed to contain wildcards: {}", mid);
        }
        Ok(Member {
            mid,
            info: None,
            liveliness: MemberLiveliness::Auto,
            lease: DEFAULT_LEASE,
            refresh_ratio: VIEW_REFRESH_LEASE_RATIO,
            priority: DEFAULT_PRIORITY,
        })
    }

    pub fn id(&self) -> &keyexpr {
        &self.mid
    }

    pub fn info<T>(mut self, i: T) -> Self
    where
        T: Into<String>,
    {
        self.info = Some(i.into());
        self
    }

    pub fn lease(mut self, d: Duration) -> Self {
        self.lease = d;
        self
    }

    pub fn liveliness(mut self, l: MemberLiveliness) -> Self {
        self.liveliness = l;
        self
    }

    pub fn refresh_ratio(mut self, r: f32) -> Self {
        self.refresh_ratio = r;
        self
    }

    pub fn priority(mut self, p: Priority) -> Self {
        self.priority = p;
        self
    }
}

struct GroupState {
    gid: String,
    local_member: Member,
    members: Mutex<HashMap<OwnedKeyExpr, (Member, Instant)>>,
    group_publisher: Publisher<'static>,
    user_events_tx: Mutex<Option<Sender<GroupEvent>>>,
    cond: Condition,
}

#[zenoh_macros::unstable]
pub struct Group {
    state: Arc<GroupState>,
    task_controller: TaskController,
}

impl fmt::Debug for Group {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Group")
            .field("state", &"..")
            .field("task_controller", &self.task_controller)
            .finish()
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        // cancel background tasks
        self.task_controller.terminate_all(Duration::from_secs(10));
    }
}

async fn keep_alive_task(state: Arc<GroupState>) {
    let mid = state.local_member.mid.clone();
    let evt = GroupNetEvent::KeepAlive(KeepAliveEvent { mid });
    let buf = bincode::serialize(&evt).unwrap();
    let period = state
        .local_member
        .lease
        .mul_f32(state.local_member.refresh_ratio);
    loop {
        tokio::time::sleep(period).await;
        tracing::trace!("Sending Keep Alive for: {}", &state.local_member.mid);
        let _ = state.group_publisher.put(buf.clone()).await;
    }
}

async fn watchdog_task(s: Arc<GroupState>, period: Duration) {
    loop {
        tokio::time::sleep(period).await;
        let now = Instant::now();
        let mut ms = s.members.lock().await;
        let expired_members = sweep_expired_members(&mut ms, now);

        for e in &expired_members {
            tracing::debug!("Member with lease expired: {}", e);
        }
        if !expired_members.is_empty() {
            tracing::debug!("Other members list: {:?}", ms.keys());
            drop(ms);
            let u_evt = &*s.user_events_tx.lock().await;
            for e in expired_members {
                if let Some(tx) = u_evt {
                    let _ = tx.send(GroupEvent::LeaseExpired(LeaseExpiredEvent { mid: e }));
                }
            }
        }
    }
}

async fn query_handler(z: Arc<Session>, state: Arc<GroupState>) {
    let qres: KeyExpr = format!("{}/{}/{}", GROUP_PREFIX, state.gid, state.local_member.mid)
        .try_into()
        .unwrap();
    tracing::debug!("Started query handler for: {}", &qres);
    let buf = bincode::serialize(&state.local_member).unwrap();
    let queryable = z.declare_queryable(&qres).await.unwrap();

    while let Ok(query) = queryable.recv_async().await {
        tracing::trace!("Serving query for: {}", &qres);
        query.reply(qres.clone(), buf.clone()).await.unwrap();
    }
}

async fn net_event_handler(z: Arc<Session>, state: Arc<GroupState>) {
    let sub = z
        .declare_subscriber(state.group_publisher.key_expr())
        .await
        .unwrap();
    while let Ok(s) = sub.recv_async().await {
        match deserialize_group_payload::<GroupNetEvent>(s.payload()) {
            Ok(evt) => match evt {
                GroupNetEvent::Join(je) => {
                    tracing::debug!("Member join: {:?}", &je.member);
                    let now = Instant::now();
                    let mut ms = state.members.lock().await;
                    let result = upsert_remote_member(
                        &mut ms,
                        je.member,
                        now,
                        MAX_REMOTE_MEMBERS,
                        MAX_REMOTE_LEASE,
                    );
                    match result {
                        UpsertMemberResult::Accepted { member, expired } => {
                            tracing::debug!("Other members list: {:?}", ms.keys());
                            state.cond.notify_all();
                            drop(ms);
                            let u_evt = &*state.user_events_tx.lock().await;
                            if let Some(tx) = u_evt {
                                for mid in expired {
                                    let _ = tx
                                        .send(GroupEvent::LeaseExpired(LeaseExpiredEvent { mid }));
                                }
                                let _ = tx.send(GroupEvent::Join(JoinEvent { member }));
                            }
                        }
                        UpsertMemberResult::RejectedInvalid => {
                            tracing::warn!(
                                "Ignoring invalid remote Join (wildcard or oversized mid/info)"
                            );
                        }
                        UpsertMemberResult::RejectedCapacity { expired } => {
                            tracing::warn!(
                                "Ignoring remote Join: group reached max remote member capacity ({})",
                                MAX_REMOTE_MEMBERS
                            );
                            drop(ms);
                            if !expired.is_empty() {
                                let u_evt = &*state.user_events_tx.lock().await;
                                if let Some(tx) = u_evt {
                                    for mid in expired {
                                        let _ =
                                            tx.send(GroupEvent::LeaseExpired(LeaseExpiredEvent {
                                                mid,
                                            }));
                                    }
                                }
                            }
                        }
                    }
                }
                GroupNetEvent::Leave(le) => {
                    tracing::debug!("Member leave: {:?}", &le.mid);
                    let mut ms = state.members.lock().await;
                    let removed = ms.remove(&le.mid).is_some();
                    tracing::debug!("Other members list: {:?}", ms.keys());
                    drop(ms);
                    if removed {
                        let u_evt = &*state.user_events_tx.lock().await;
                        if let Some(tx) = u_evt {
                            let _ = tx.send(GroupEvent::Leave(le));
                        }
                    }
                }
                GroupNetEvent::KeepAlive(kae) => {
                    if !validate_remote_mid(&kae.mid) {
                        tracing::warn!("Ignoring KeepAlive with invalid member id: {:?}", &kae.mid);
                        continue;
                    }
                    tracing::debug!(
                        "KeepAlive from {} ({})",
                        &kae.mid,
                        if kae.mid.ne(&state.local_member.mid) {
                            "other"
                        } else {
                            "myself"
                        }
                    );
                    if kae.mid.ne(&state.local_member.mid) {
                        let (unknown, expired_before_query, at_capacity) = {
                            let mut mm = state.members.lock().await;
                            match mm.remove(&kae.mid) {
                                Some((m, _)) => {
                                    tracing::trace!("Updating leasefor: {:?}", &kae.mid);
                                    let alive_till = compute_member_expiry(
                                        Instant::now(),
                                        m.lease,
                                        MAX_REMOTE_LEASE,
                                    );
                                    mm.insert(m.mid.clone(), (m, alive_till));
                                    (false, Vec::new(), false)
                                }
                                None => {
                                    if mm.len() >= MAX_REMOTE_MEMBERS {
                                        let expired =
                                            sweep_expired_members(&mut mm, Instant::now());
                                        let still_full = mm.len() >= MAX_REMOTE_MEMBERS;
                                        (true, expired, still_full)
                                    } else {
                                        (true, Vec::new(), false)
                                    }
                                }
                            }
                        };
                        if !expired_before_query.is_empty() {
                            let u_evt = &*state.user_events_tx.lock().await;
                            if let Some(tx) = u_evt {
                                for mid in expired_before_query {
                                    let _ = tx
                                        .send(GroupEvent::LeaseExpired(LeaseExpiredEvent { mid }));
                                }
                            }
                        }
                        if unknown {
                            if at_capacity {
                                tracing::warn!(
                                    "Ignoring KeepAlive from unknown member {}: group at max remote member capacity ({})",
                                    &kae.mid,
                                    MAX_REMOTE_MEMBERS
                                );
                                continue;
                            }
                            tracing::debug!(
                                "Received Keep Alive from unknown member: {}",
                                &kae.mid
                            );
                            let qres = format!("{}/{}/{}", GROUP_PREFIX, state.gid, kae.mid);
                            // @TODO: we could also send this member info
                            let qc = zenoh::query::ConsolidationMode::None;
                            tracing::trace!("Issuing Query for {}", &qres);
                            let Ok(receiver) = z.get(&qres).consolidation(qc).await else {
                                tracing::warn!("Failed issuing query for {}", &qres);
                                continue;
                            };

                            while let Ok(reply) = receiver.recv_async().await {
                                match reply.result() {
                                    Ok(sample) => {
                                        match deserialize_group_payload::<Member>(sample.payload())
                                        {
                                            Ok(m) => {
                                                if m.mid != kae.mid {
                                                    tracing::warn!(
                                                        "Ignoring Member reply with mismatched mid {} (expected {})",
                                                        &m.mid,
                                                        &kae.mid
                                                    );
                                                    continue;
                                                }
                                                tracing::debug!(
                                                    "Received member information: {:?}",
                                                    &m
                                                );
                                                let result = {
                                                    let mut mm = state.members.lock().await;
                                                    let res = upsert_remote_member(
                                                        &mut mm,
                                                        m,
                                                        Instant::now(),
                                                        MAX_REMOTE_MEMBERS,
                                                        MAX_REMOTE_LEASE,
                                                    );
                                                    if matches!(
                                                        res,
                                                        UpsertMemberResult::Accepted { .. }
                                                    ) {
                                                        tracing::debug!(
                                                            "Other members list: {:?}",
                                                            mm.keys()
                                                        );
                                                        state.cond.notify_all();
                                                    }
                                                    res
                                                };
                                                match result {
                                                    UpsertMemberResult::Accepted {
                                                        member,
                                                        expired,
                                                    } => {
                                                        // Advertise a JoinEvent
                                                        let u_evt =
                                                            &*state.user_events_tx.lock().await;
                                                        if let Some(tx) = u_evt {
                                                            for mid in expired {
                                                                let _ = tx
                                                                    .send_async(
                                                                        GroupEvent::LeaseExpired(
                                                                            LeaseExpiredEvent {
                                                                                mid,
                                                                            },
                                                                        ),
                                                                    )
                                                                    .await;
                                                            }
                                                            let je = JoinEvent { member };
                                                            let _ = tx
                                                                .send_async(GroupEvent::Join(je))
                                                                .await;
                                                        }
                                                    }
                                                    UpsertMemberResult::RejectedInvalid => {
                                                        tracing::warn!(
                                                            "Ignoring invalid Member info received for {}",
                                                            &kae.mid
                                                        );
                                                    }
                                                    UpsertMemberResult::RejectedCapacity {
                                                        expired,
                                                    } => {
                                                        tracing::warn!(
                                                            "Ignoring Member info for {}: group at max capacity ({})",
                                                            &kae.mid,
                                                            MAX_REMOTE_MEMBERS
                                                        );
                                                        if !expired.is_empty() {
                                                            let u_evt =
                                                                &*state.user_events_tx.lock().await;
                                                            if let Some(tx) = u_evt {
                                                                for mid in expired {
                                                                    let _ = tx
                                                                        .send_async(
                                                                            GroupEvent::LeaseExpired(
                                                                                LeaseExpiredEvent {
                                                                                    mid,
                                                                                },
                                                                            ),
                                                                        )
                                                                        .await;
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                            Err(e) => {
                                                tracing::warn!(
                                                    "Unable to deserialize the Member info received: {}",
                                                    e
                                                );
                                            }
                                        }
                                    }
                                    Err(e) => {
                                        tracing::warn!("Error received: {:?}", e);
                                    }
                                }
                            }
                        }
                    } else {
                        tracing::trace!("KeepAlive from Local Participant -- Ignoring");
                    }
                }
            },
            Err(e) => {
                tracing::warn!("Failed decoding net-event due to: {:?}", e);
            }
        }
    }
}

impl Group {
    pub async fn join<T>(z: Arc<Session>, group: T, with: Member) -> ZResult<Group>
    where
        T: TryInto<OwnedKeyExpr>,
        <T as TryInto<OwnedKeyExpr>>::Error: Into<ZError>,
    {
        let group: OwnedKeyExpr = group.try_into().map_err(|e| e.into())?;
        if group.is_wild() {
            bail!("Group ID is not allowed to contain wildcards: {}", group);
        }

        let event_expr = format!("{GROUP_PREFIX}/{group}/{EVENT_POSTFIX}");
        let publisher = z
            .declare_publisher(event_expr)
            .priority(with.priority)
            .await
            .unwrap();
        let state = Arc::new(GroupState {
            gid: String::from(group),
            local_member: with.clone(),
            members: Mutex::new(Default::default()),
            group_publisher: publisher,
            user_events_tx: Mutex::new(Default::default()),
            cond: Condition::new(),
        });
        let is_auto_liveliness = matches!(with.liveliness, MemberLiveliness::Auto);

        // announce the member:
        tracing::debug!("Sending Join Message for local member: {:?}", &with);
        let join_evt = GroupNetEvent::Join(JoinEvent { member: with });
        let buf = bincode::serialize(&join_evt).unwrap();
        let _ = state.group_publisher.put(buf).await;

        let task_controller = TaskController::default();
        // If the liveliness is manual it is the user who has to assert it.
        if is_auto_liveliness {
            task_controller.spawn_abortable(keep_alive_task(state.clone()));
        }
        task_controller.spawn_abortable(net_event_handler(z.clone(), state.clone()));
        task_controller.spawn_abortable(query_handler(z.clone(), state.clone()));
        task_controller.spawn_abortable(watchdog_task(state.clone(), Duration::from_secs(1)));
        Ok(Group {
            state,
            task_controller,
        })
    }

    /// Returns a receivers that will allow to receive notifications for group events.
    /// Notice that there can be a single subscription at the time, each call to subscribe
    /// will cancel the previous subscription.
    pub async fn subscribe(&self) -> Receiver<GroupEvent> {
        let (tx, rx) = flume::unbounded();
        *self.state.user_events_tx.lock().await = Some(tx);
        rx
    }

    /// Returns the group identifier.
    pub fn group_id(&self) -> &str {
        &self.state.gid
    }

    /// Returns this member identifier.
    pub fn local_member_id(&self) -> &str {
        &self.state.local_member.mid
    }

    /// Returns the current group view, in other terms the list
    /// of group members.
    pub async fn view(&self) -> Vec<Member> {
        let mut ms: Vec<Member> = self
            .state
            .members
            .lock()
            .await
            .iter()
            .map(|e| e.1 .0.clone())
            .collect();
        ms.push(self.state.local_member.clone());
        ms
    }

    /// Wait for a view size to be established or times out. The resulting selector parameters
    /// indicates whether the desired view size has been established.
    pub async fn wait_for_view_size(&self, size: usize, timeout: Duration) -> bool {
        if self.state.members.lock().await.len() + 1 >= size {
            true
        } else {
            // let s = self.state.clone();
            let f = async {
                loop {
                    let ms = self.state.members.lock().await;
                    if ms.len() + 1 >= size {
                        return true;
                    } else {
                        self.state.cond.wait(ms).await;
                    }
                }
            };
            let r: bool = select! {
                p = f.fuse() => p,
                _ = tokio::time::sleep(timeout).fuse() => false,
            };
            r
        }
    }

    /// Returns the current group size.
    pub async fn size(&self) -> usize {
        let ms = self.state.members.lock().await;
        ms.len() + 1 // with +1 being the local member
    }

    /// Returns the evental leader for this group. Notice that a view change may cause
    /// a change on leader. Thus it is wise to always get the leader after a view change.
    pub async fn leader(&self) -> Member {
        use std::cmp::Ordering;
        let group = self.view().await;
        let mut leader = self.state.local_member.clone();
        for m in group {
            if leader.id().as_str().cmp(m.id().as_str()) == Ordering::Less {
                leader = m
            }
        }
        leader
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bincode_rejects_crafted_4eib_allocation_payloads() {
        // Crafted GroupNetEvent::Join (variant 0u32 LE) with mid length = 1u64 << 62 (4 EiB)
        let mut crafted_event = Vec::with_capacity(12);
        crafted_event.extend_from_slice(&0u32.to_le_bytes());
        crafted_event.extend_from_slice(&(1u64 << 62).to_le_bytes());
        let event_res = deserialize_group_payload::<GroupNetEvent>(&ZBytes::from(crafted_event));
        assert!(
            matches!(
                event_res.as_ref().err().map(|e| e.as_ref()),
                Some(bincode::ErrorKind::SizeLimit)
            ),
            "expected SizeLimit error for crafted GroupNetEvent, got {event_res:?}"
        );

        // Crafted GroupNetEvent::Join with valid mid ("m1") and info: Some(String of len 1 << 62)
        let mut crafted_info_event = Vec::new();
        crafted_info_event.extend_from_slice(&0u32.to_le_bytes()); // GroupNetEvent::Join
        crafted_info_event.extend_from_slice(&2u64.to_le_bytes()); // mid len = 2
        crafted_info_event.extend_from_slice(b"m1");
        crafted_info_event.push(1u8); // Option::Some
        crafted_info_event.extend_from_slice(&(1u64 << 62).to_le_bytes()); // info len = 4 EiB
        let info_event_res =
            deserialize_group_payload::<GroupNetEvent>(&ZBytes::from(crafted_info_event));
        assert!(
            matches!(
                info_event_res.as_ref().err().map(|e| e.as_ref()),
                Some(bincode::ErrorKind::SizeLimit)
            ),
            "expected SizeLimit error for crafted info GroupNetEvent, got {info_event_res:?}"
        );

        // Crafted Member reply with mid length = 1u64 << 62 (4 EiB)
        let crafted_member = (1u64 << 62).to_le_bytes().to_vec();
        let member_res = deserialize_group_payload::<Member>(&ZBytes::from(crafted_member));
        assert!(
            matches!(
                member_res.as_ref().err().map(|e| e.as_ref()),
                Some(bincode::ErrorKind::SizeLimit)
            ),
            "expected SizeLimit error for crafted Member, got {member_res:?}"
        );

        // Oversized raw payload > MAX_GROUP_PAYLOAD_BYTES is rejected before allocation
        let oversized = vec![0u8; MAX_GROUP_PAYLOAD_BYTES + 1];
        let oversized_res = deserialize_group_payload::<GroupNetEvent>(&ZBytes::from(oversized));
        assert!(
            matches!(
                oversized_res.as_ref().err().map(|e| e.as_ref()),
                Some(bincode::ErrorKind::SizeLimit)
            ),
            "expected SizeLimit error for oversized payload, got {oversized_res:?}"
        );
    }

    #[test]
    fn bincode_wire_compatibility_roundtrip() {
        let member = Member::new("member/alpha")
            .unwrap()
            .info("zone=eu-west")
            .lease(Duration::from_secs(30))
            .liveliness(MemberLiveliness::Manual)
            .refresh_ratio(0.5);

        // Round-trip GroupNetEvent::Join encoded with legacy `bincode::serialize`
        let join_evt = GroupNetEvent::Join(JoinEvent {
            member: member.clone(),
        });
        let encoded_join = bincode::serialize(&join_evt).unwrap();
        let decoded_join =
            deserialize_group_payload::<GroupNetEvent>(&ZBytes::from(encoded_join)).unwrap();
        match decoded_join {
            GroupNetEvent::Join(je) => {
                assert_eq!(je.member.mid, member.mid);
                assert_eq!(je.member.info, member.info);
                assert_eq!(je.member.lease, member.lease);
                assert_eq!(je.member.refresh_ratio, member.refresh_ratio);
                assert!(matches!(je.member.liveliness, MemberLiveliness::Manual));
            }
            other => panic!("expected Join, got {other:?}"),
        }

        // Round-trip GroupNetEvent::KeepAlive encoded with legacy `bincode::serialize`
        let ka_evt = GroupNetEvent::KeepAlive(KeepAliveEvent {
            mid: member.mid.clone(),
        });
        let encoded_ka = bincode::serialize(&ka_evt).unwrap();
        let decoded_ka =
            deserialize_group_payload::<GroupNetEvent>(&ZBytes::from(encoded_ka)).unwrap();
        match decoded_ka {
            GroupNetEvent::KeepAlive(ka) => assert_eq!(ka.mid, member.mid),
            other => panic!("expected KeepAlive, got {other:?}"),
        }

        // Round-trip GroupNetEvent::Leave encoded with legacy `bincode::serialize`
        let leave_evt = GroupNetEvent::Leave(LeaveEvent {
            mid: member.mid.clone(),
        });
        let encoded_leave = bincode::serialize(&leave_evt).unwrap();
        let decoded_leave =
            deserialize_group_payload::<GroupNetEvent>(&ZBytes::from(encoded_leave)).unwrap();
        match decoded_leave {
            GroupNetEvent::Leave(le) => assert_eq!(le.mid, member.mid),
            other => panic!("expected Leave, got {other:?}"),
        }

        // Round-trip Member reply encoded with legacy `bincode::serialize` (including trailing bytes)
        let mut encoded_member = bincode::serialize(&member).unwrap();
        encoded_member.extend_from_slice(&[0xDE, 0xAD]);
        let decoded_member =
            deserialize_group_payload::<Member>(&ZBytes::from(encoded_member)).unwrap();
        assert_eq!(decoded_member.mid, member.mid);
        assert_eq!(decoded_member.info, member.info);
        assert_eq!(decoded_member.lease, member.lease);
    }

    #[test]
    fn member_table_bounds_capacity_info_and_lease() {
        let mut members: HashMap<OwnedKeyExpr, (Member, Instant)> = HashMap::new();
        let base = Instant::now();
        let max_members = 4;

        // 1. Extreme remote lease (u64::MAX) is clamped cleanly with no overflow panic
        let extreme_lease_member = Member::new("m0")
            .unwrap()
            .lease(Duration::from_secs(u64::MAX));
        match upsert_remote_member(
            &mut members,
            extreme_lease_member,
            base,
            max_members,
            MAX_REMOTE_LEASE,
        ) {
            UpsertMemberResult::Accepted { member, expired } => {
                assert!(expired.is_empty());
                assert_eq!(member.lease, MAX_REMOTE_LEASE);
            }
            _ => panic!("expected clamped lease member to be accepted"),
        }
        assert_eq!(members.len(), 1);
        let stored_expiry = members
            .get(&OwnedKeyExpr::try_from("m0").unwrap())
            .unwrap()
            .1;
        assert_eq!(stored_expiry, base + MAX_REMOTE_LEASE);

        // 2. Oversized info (> MAX_MEMBER_INFO_LEN) is rejected
        let oversized_info_member = Member::new("m_big")
            .unwrap()
            .info("x".repeat(MAX_MEMBER_INFO_LEN + 1));
        assert!(matches!(
            upsert_remote_member(
                &mut members,
                oversized_info_member,
                base,
                max_members,
                MAX_REMOTE_LEASE
            ),
            UpsertMemberResult::RejectedInvalid
        ));
        assert_eq!(members.len(), 1);

        // 3. Oversized or wildcard mid is rejected
        let oversized_mid = OwnedKeyExpr::try_from("a".repeat(MAX_MEMBER_ID_LEN + 1)).unwrap();
        let oversized_mid_member = Member {
            mid: oversized_mid,
            info: None,
            liveliness: MemberLiveliness::Auto,
            lease: DEFAULT_LEASE,
            refresh_ratio: VIEW_REFRESH_LEASE_RATIO,
            priority: DEFAULT_PRIORITY,
        };
        assert!(matches!(
            upsert_remote_member(
                &mut members,
                oversized_mid_member,
                base,
                max_members,
                MAX_REMOTE_LEASE
            ),
            UpsertMemberResult::RejectedInvalid
        ));
        let wild_mid_member = Member {
            mid: OwnedKeyExpr::try_from("bad/**").unwrap(),
            info: None,
            liveliness: MemberLiveliness::Auto,
            lease: DEFAULT_LEASE,
            refresh_ratio: VIEW_REFRESH_LEASE_RATIO,
            priority: DEFAULT_PRIORITY,
        };
        assert!(matches!(
            upsert_remote_member(
                &mut members,
                wild_mid_member,
                base,
                max_members,
                MAX_REMOTE_LEASE
            ),
            UpsertMemberResult::RejectedInvalid
        ));

        // 4. Fill remaining capacity with short-lived valid members
        for idx in 1..max_members {
            let m = Member::new(format!("m{idx}"))
                .unwrap()
                .info("ok")
                .lease(Duration::from_secs(5));
            assert!(matches!(
                upsert_remote_member(&mut members, m, base, max_members, MAX_REMOTE_LEASE),
                UpsertMemberResult::Accepted { .. }
            ));
        }
        assert_eq!(members.len(), max_members);

        // 5. Updating an existing member while at capacity is still allowed
        let renewal = Member::new("m1")
            .unwrap()
            .info("updated")
            .lease(Duration::from_secs(5));
        assert!(matches!(
            upsert_remote_member(
                &mut members,
                renewal,
                base + Duration::from_secs(1),
                max_members,
                MAX_REMOTE_LEASE
            ),
            UpsertMemberResult::Accepted { .. }
        ));
        assert_eq!(members.len(), max_members);

        // 6. New member beyond capacity while none are expired is rejected
        let overflow = Member::new("m_overflow")
            .unwrap()
            .lease(Duration::from_secs(10));
        assert!(matches!(
            upsert_remote_member(
                &mut members,
                overflow,
                base + Duration::from_secs(2),
                max_members,
                MAX_REMOTE_LEASE
            ),
            UpsertMemberResult::RejectedCapacity { .. }
        ));
        assert_eq!(members.len(), max_members);

        // 7. Once earlier members expire, sweeping frees slots and lets new valid member join
        let after_expiry = base + Duration::from_secs(10);
        let replacement = Member::new("m_new").unwrap().lease(Duration::from_secs(10));
        match upsert_remote_member(
            &mut members,
            replacement,
            after_expiry,
            max_members,
            MAX_REMOTE_LEASE,
        ) {
            UpsertMemberResult::Accepted { member, expired } => {
                assert_eq!(member.id().as_str(), "m_new");
                assert_eq!(expired.len(), 3, "m1, m2, m3 should be swept on expiry");
            }
            _ => panic!("expected replacement member to be accepted after sweep"),
        }
        assert_eq!(members.len(), 2); // m0 (long clamped lease) + m_new
    }
}
