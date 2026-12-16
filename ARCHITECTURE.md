# Architecture

The kernel in `core/src/kernel.rs` owns the state: schema, keys, tasks, compute jobs, device leases, the accepted-command log, and the capabilities minted at boot.

A capability is bound to one layer. Presenting it as another layer is denied. No bus token can grant or revoke.

| Layer | Name | What it may do |
| --- | --- | --- |
| 1 | core | Not a bus participant. Owns state, the log, and the tokens. |
| 2 | operator | Read, and complete a job whose route is `operator`. Handshake `1` only. |
| 3 | bridge | Read. It does not complete a compute job on this fork. |
| 4 | host | Read, schedule, and the handshake. Completes a job only when the route is `host`. Supplies `now_ms`. Holds no state. The process is `core-host`. It opens only the outer door. |
| 5 | ui | Read, write, schedule, and submit compute. Cannot open a device. |
| 6 | adapter | Read, and `peripheral.open`. |

One MCP engine, two doors, same kernel. The inner lock is in-process for Layer 1 and the operator. The outer door is `core_mcp_dispatch` for the host, the UI, and the adapter. The outer door does not list or run `inner_*` tools.

Mutations that enter the log: `state.put`, `state.delete`, `task.schedule`, `compute.submit`, `compute.complete`, `peripheral.open`. Queries do not, and they do not change the hash.

`task.due` takes `now_ms` in the payload. The kernel has no clock.

`dot` is the only admitted compute op. Vectors are `i64`, length 1..=64, equal length. Overflow is refused before a job is stored. Completion is accepted from the operator when the route is `operator`, and from the host when the route is `host`. `output.value` must equal the product Layer 1 recomputes. Floats are not in the acceptance test. Handshake `2` is not a route.

## Master rule

Hybrid, with the commit rule locked. The mobile operator in `operator/synthetic_mobile/src/lib.rs` is portable Rust. It does not link `candle-core`. Bazel does not load `rules_apple`.

Only `dot` may enter the SHA-256 state hash and `log.replay`. `vector_dot`, `cosine_similarity`, `matmul_q8`, and `stream_step` may run inside the code-`1` library. Scaled and folded results stay there. `int_dot` is not a name. A submit of any other compute op is `schema` and does not store a job.

`core_build_update_device_pressure` reports thermal state and free memory. It does not grant a scope. The two doors stay `open_inner_lock` and `open_outer_gateway`. FFI is `core_mcp_dispatch` and cannot open the inner lock. This fork ships a static archive. The iOS `-force_load` line lives in the podspec, not in a framework rule. There is no Kotlin file and no Mojo target. `bazel test //schemas:bridge_schema_parity_test` rejects an outer method that starts with `inner_` and rejects a synthetic operator that drops a schema op.

`peripheral.open` admits `camera`, `mic`, `files`, `notifications`, `calendar`, `haptics`. The kernel returns a lease id. It does not open the device.

The state hash is SHA-256 of a canonical encoding. Object key order is not part of the state. Denied commands stay in a ring of 32 and are not part of the hash.

`export_snapshot` is a kernel API. It contains the seed. The host door strips `seed_hex` before the image leaves the process. Import puts that seed back only in memory, replays the log, and requires `state_hash` to match. Schema 0 normalizes to 1. A newer schema is rejected. Do not put the seed on the bus.
