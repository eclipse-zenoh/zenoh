# Zenoh #2952 scope

Inspected upstream `main` on 2026-11-29 at `72ea967c9fe8f19d770e6e7f99fa293132754d19`, the same commit as the report. The issue is open, and the reentrant lock cycle is still present in that source. PR #2955 is open and unmerged at `5168ce42da7fe2e81d91fa46e77ab6ae422a2c13`. [Issue #2952](https://github.com/eclipse-zenoh/zenoh/issues/2952) · [PR #2955](https://github.com/eclipse-zenoh/zenoh/pull/2955)

## Affected behavior

The affected component is Rust unicast transport teardown in `zenoh-transport`. The public symptom is that `Session::close().wait()` on the local peer returns a timeout error when called synchronously from the liveliness subscriber's `Delete` callback during remote TCP peer teardown. The reporter measured about 10 seconds on macOS Apple Silicon. Expected behavior is for the default close to succeed promptly and finish the rest of session/runtime shutdown so the callback can return and the original transport teardown can finish. The issue's regression uses a five-second assertion. [Issue description and reproducer](https://github.com/eclipse-zenoh/zenoh/issues/2952)

The report exercises universal TCP unicast with `unstable` and `transport_tcp`. Low-latency unicast has the same status-lock and synchronous notification pattern, so it belongs in regression coverage. The trigger is the synchronous teardown notification that reenters close. The issue demonstrates it through liveliness and supplies evidence for that callback path. Multicast group teardown deregisters before notifying, and multicast peer teardown releases the peer-map lock before invoking `closed()`. Those paths lack the inspected unicast lock cycle.

## Baseline inspection

| Baseline file and lines | Observation |
| --- | --- |
| `io/zenoh-transport/src/unicast/universal/transport.rs:154`, `:401` | `delete()` takes the status mutex, marks the transport closed, takes the callback and links, awaits link shutdown, and calls `cb.closed()` under the guard. It drops the guard before deregistering. `close()` calls `delete()`. |
| `io/zenoh-transport/src/unicast/lowlatency/transport.rs:110`, `:123` | `delete()` also holds the status guard through task drain, link shutdown, and the synchronous `closed()` callback before deregistration. |
| `zenoh/src/net/runtime/mod.rs:1223`, `zenoh/src/net/primitives/demux.rs:231`, `zenoh/src/net/routing/dispatcher/face.rs:726`, `zenoh/src/api/session.rs:3270` | The runtime handler invokes the demux, which closes the face. The face unpropagates removed tokens and sends the queued declarations. On `UndeclareToken`, the session drops its state guard and dispatches the liveliness delete synchronously. |
| `zenoh/src/api/session.rs:3712`, `zenoh/src/net/runtime/mod.rs:1315`, `io/zenoh-transport/src/manager.rs:721`, `io/zenoh-transport/src/unicast/manager.rs:355` | Closing a session that owns its runtime reaches `close_unicast()`. The manager drains the transport map and awaits close on each entry, including the transport whose callback is still on the stack. That transport's inner `delete()` waits for the status guard held by the outer `delete()`. |
| `zenoh/src/api/builders/close.rs:55`, `:90`, `:128` | `.wait()` drives the close future synchronously. Its default 10-second timeout drops the pending inner future and returns an error. Shutdown code after the blocked await is skipped. |
| `io/zenoh-transport/src/unicast/manager.rs:495`, `:794`, `:931` | The peer-ID map determines transport reuse or creation, and baseline deregistration removes by peer ID. The status and registration lifetime therefore matter for same-peer handshakes during teardown. |

Local verification was focused code inspection. PR #2955 reports that its two TCP callback regressions exceeded the five-second test bound on this baseline and passed on the PR. It also reports passing independent-close and cancellation/reconnect controls at its current head. Those runtime results are from the PR author. [PR verification](https://github.com/eclipse-zenoh/zenoh/pull/2955)

## Compatibility and proposed acceptance criteria

The baseline comments explicitly use the status guard to order closing notifications against `new_transport`. The issue cautions that an unconditional early return from a repeated `delete()` could let an independent close return before the transport is gone. Treat the following as proposed criteria based on those constraints and the review concerns in the card.

1. In the two-peer TCP liveliness regression, wait for the remote token to be observable, close the remote peer, and require the local `Delete` callback's default `Session::close().wait()` to return `Ok(())` within five seconds despite the original teardown still being on the callback stack. Verify that teardown drains and deregisters the transport after the callback returns. Cover universal and low-latency unicast.
2. Gate the `closed()` callback and confirm that close initiated independently for that transport remains pending through notification and deregistration. Confirm that the transport emits its close notification once. Preserve the public close API and its existing timeout behavior.
3. During link shutdown and during close notification, prevent a handshake from reusing the closing transport or publishing a replacement for the same Zenoh ID. After notification and deregistration, a reconnect should succeed. An old close must never remove the replacement's registration.
4. Cancel a transport close at a gated link-shutdown await and race a same-peer handshake. A subsequent close must complete the original shutdown before notification and deregistration. Verify one close notification, no premature peer reuse, and successful reconnection after teardown. Run this for both unicast implementations.
5. Keep the fix compatible with the declared Rust 1.75.0 minimum and the existing wire protocol. The repository's Rust 1.75 CI failure needs an independent resolution before the required CI gate can pass. [Workspace rust-version](https://github.com/eclipse-zenoh/zenoh/blob/72ea967c9fe8f19d770e6e7f99fa293132754d19/Cargo.toml#L82) · [CI workflow](https://github.com/eclipse-zenoh/zenoh/blob/72ea967c9fe8f19d770e6e7f99fa293132754d19/.github/workflows/ci.yml#L85-L112)

## Maintainer input and CI

GitHub returned zero issue comments. The issue timeline links #2955, whose conversation contains a Codecov report and a comment from PR author `milyin` (GitHub association `MEMBER`) asking for a repository-wide MSRV decision or an upstream fix to rebase onto. GitHub returned zero submitted reviews and zero inline review comments. Independent close completion and cancellation safety are review context supplied with the card, with tests described in the PR. The confirmed issue scope can proceed without a further behavior decision. The open maintainer question is how to restore Rust 1.75 dependency resolution. [Issue timeline](https://github.com/eclipse-zenoh/zenoh/issues/2952) · [MSRV discussion](https://github.com/eclipse-zenoh/zenoh/pull/2955#issuecomment-7248842161)

Both Ubuntu job logs show Cargo 1.75 downloading `getrandom 0.4.3` and rejecting its manifest because it requires `edition2024`, before Zenoh compiles. This happened on unchanged `main` and on the PR head. The workflow's aggregate `CI status checks` job depends on the Rust check. [Main rerun](https://github.com/eclipse-zenoh/zenoh/actions/runs/45211177219/job/141185519999) · [PR job](https://github.com/eclipse-zenoh/zenoh/actions/runs/46211750441/job/141186849745) · [Aggregate job](https://github.com/eclipse-zenoh/zenoh/blob/72ea967c9fe8f19d770e6e7f99fa293132754d19/.github/workflows/ci.yml#L600-L627)

## Commands and results

Run from the card's repository root. `base` below identifies the inspected revision.

```bash
git fetch origin main
git log -1 --format='%H %as %s' FETCH_HEAD
git ls-remote --symref origin HEAD refs/heads/main refs/pull/2955/head
base=72ea967c9fe8f19d770e6e7f99fa293132754d19
git show "$base:io/zenoh-transport/src/unicast/universal/transport.rs" |
  nl -ba | sed -n '154,183p;401,424p'
git show "$base:io/zenoh-transport/src/unicast/lowlatency/transport.rs" |
  nl -ba | sed -n '110,153p'
git show "$base:io/zenoh-transport/src/unicast/manager.rs" |
  nl -ba | sed -n '355,376p;495,548p;794,818p;931,939p'
git grep -nE 'fn (closed|send_close)|async fn close_inner|UndeclareToken' "$base" -- \
  zenoh/src/net/runtime/mod.rs zenoh/src/net/primitives/demux.rs \
  zenoh/src/net/routing/dispatcher/face.rs zenoh/src/api/session.rs
git show "$base:zenoh/src/api/builders/close.rs" | nl -ba | sed -n '54,60p;90,101p;124,141p'
git grep -n '1.75\|CI status checks' "$base" -- Cargo.toml .github/workflows/ci.yml
```

Fetch and remote lookup agreed on `72ea967c9fe8f19d770e6e7f99fa293132754d19` for upstream `main`. The source reads produced the lock and callback sequence above. The remote PR ref pointed to `5168ce42da7fe2e81d91fa46e77ab6ae422a2c13`.

```bash
repo=eclipse-zenoh/zenoh
gh api "repos/$repo/issues/2952" --jq '{state, comments}'
gh api "repos/$repo/issues/2952/comments" --paginate --jq 'length'
gh api "repos/$repo/issues/2952/timeline" --paginate --jq '.[].source.issue.html_url'
gh api "repos/$repo/issues/2955/comments" --paginate --jq '.[] | {body, author_association, html_url}'
gh api "repos/$repo/pulls/2955/comments" --paginate --jq 'length'
gh api "repos/$repo/pulls/2955/reviews" --paginate --jq 'length'
gh pr view 2955 --repo "$repo" --json baseRefName,headRefName,headRefOid,state,mergedAt
for job in 141185519999 141186849745; do
  gh api --allow-escape-sequences "repos/$repo/actions/jobs/$job/logs" |
    sed -E 's/\x1b\[[0-9;]*[[:alpha:]]//g' |
    rg 'Downloaded getrandom v0\.4\.3|getrandom-0\.4\.3/Cargo.toml|feature .edition2024. is required'
done
```

The issue and PR were open. The issue comment count, PR inline comment count, and PR submitted review count were all zero. The job-log filter matched the dependency download, manifest path, and edition error for both jobs.
