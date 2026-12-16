# Apple Core

Apple Core is the App Store build of the six-layer kernel. It keeps a single Rust authority for state, persistence, and checks, and it links a synthetic operator for compute. The repository is a fork of [The 6-Layer Core Build Architecture](https://github.com/romero429-collab/The-6-layer-core-build-architecture) at tag `v1` (`a6f8203`). Changes in this tree stay here. They are not merged back onto that tag. [amazon-core](https://github.com/romero429-collab/amazon-core) and [android-core](https://github.com/romero429-collab/android-core) are separate store forks.

The target is the Apple App Store on iOS, not Play and not Vega OS. The shipping compute artifact is a static archive. The podspec passes `-force_load`, because Xcode strips a static archive when Swift never names the C symbols. This repository does not contain a Mojo toolchain, a Kotlin adapter, or a 16 KB Android shared library. `rules_apple` is not loaded, and this tree does not build an XCFramework.

## Contract

A downstream project depends on this repository and talks to the `core-host` process. It does not link a second kernel, and it does not send a capability, a layer code, or a seed.

| Subject | Rule |
|---|---|
| State | One kernel. The state hash is SHA-256 of the canonical encoding. `log.replay` must reproduce that hash. |
| Commit | The only committed compute operation is integer `dot`. Each vector is `i64`, length 1 through 64, and the lengths must match. Overflow is refused before a job is stored. Layer 1 recomputes the product. `[1, 2] · [3, 4] = 11`. |
| Advisory | `vector_dot`, `cosine_similarity`, `matmul_q8`, and `stream_step` may run inside the synthetic library. They are not kernel operations, and they do not enter the hash. |
| Doors | The doors are `ui`, `adapter`, `host`, `operator`, `pressure`, and `mcp`. The operator door accepts advisory calls only. |
| MCP | The process exposes the outer door only. The tools are `query_state` and `schedule_task`. A call whose name starts with `inner_` is `SECURITY_DENIED`. |
| Snapshot | `snapshot.export` and `snapshot.import` are host-door operations. The image carries `schema`, `log`, and `state_hash`. It does not carry `seed_hex`. Import uses the seed already held by the process and rejects a hash mismatch. |
| Handshake | Code `1` selects the synthetic operator. Any other code, including `0` and `2`, sets the route to `host`. |

This contract does not include `candle-core`, `rules_apple`, `rules_mojo`, an inner door on `core-host`, or a runtime load of a native Mojo library.

## Layers

Layer 1 holds the state. The other layers do not.

| Layer | Role | Holds state | In this tree |
|---|---|---|---|
| 1 | Core. Rules, snapshots, scheduling, and authority. | Yes | `core/` |
| 2 | Operator. Subordinate compute. Static archive. | No | `operator/synthetic_mobile` |
| 3 | Bridge. JSON over a C boundary. It does not complete a job. | No | `bridge/kernel.h`, `core/src/ffi.rs` |
| 4 | Host. Supplies `now_ms`. The kernel does not read a clock. | No | `host/` |
| 5 | Caller. Cannot open a device and cannot grant a capability. | No | Door lines. The caller holds no token. |
| 6 | Swift. The podspec passes `-force_load`. No Kotlin. | No | `adapters/expo-core-bridge/ios` |

The build is Layer 1, the bridge, the host, the Swift caller, and the synthetic archive.

## Handshake

The host makes one handshake call, and the target must be `mobile`. A second call is refused. A desktop target is refused. The chosen route is part of the state hash, so replay follows the same route.

1. **Synthetic.** A registered handshake that returns `1` routes the job to the operator. Layer 1 still recomputes integer `dot` before the hash moves.
2. **Host reroute.** Any other return, including `0` and `2`, sets `via` to `host`. The operator cannot complete that job. The host can. Layer 1 checks the product in either case.

A missing symbol, a panic, or a call that never returns breaks the contract. A result is data. Layer 1 accepts it only when it matches the value Layer 1 recomputes.

## Authority

Layer 1 is not a participant on the bus. An outer layer cannot grant or revoke a capability. A capability is bound to the layer that minted it. The UI token cannot open the camera. The adapter token can. A missing capability does not move the state hash. Object key order is not part of the state. Overflow is refused before a job exists. Replay of the command log reproduces the state hash. A snapshot round-trips, and a tampered snapshot is rejected. The same seed mints the same tokens. Due tasks follow the `now_ms` supplied by the caller, not a wall clock.

The snapshot is the durable image. Import recomputes the hash and rejects a mismatch. The kernel export contains the seed. The host door removes `seed_hex` before the image leaves the process, and import restores that seed only in memory.

## Host process

`core-host` is the Layer 4 process. It registers handshake `1` or handshake `0` and then reads commands from standard input. The boot line reports the handshake, the route, and the state hash. It does not report the seed or a token.

`compute.complete` is not a client operation. On handshake `1`, the process runs `dot` in the synthetic library and Layer 1 recomputes the product. On handshake `0`, the route is `host` and this process leaves the job pending. Advisory operations and pressure reports never enter the hash. The process does not open the inner lock.

```bash
cargo run -p core-host -- --handshake 1
```

## Build

`//:core_build_layer2` is the synthetic static archive in [operator/synthetic_mobile](operator/synthetic_mobile). `//:core_build_layer2_mobile_stub` returns handshake `0`, which the kernel treats as the host reroute. The host links the synthetic archive beside `//core:kernel`.

The Swift bridge is [adapters/expo-core-bridge/ios](adapters/expo-core-bridge/ios). `CoreBuildBridge.podspec` passes `-force_load`. It does not mint a capability from the caller.

Pressure is reported with `core_build_update_device_pressure(thermal_level, available_mb)`. Thermal level `3`, or fewer than 256 MiB free, returns `RESOURCE_THROTTLED` before the call runs. Thermal level `2`, or fewer than 512 MiB free, cuts the 128 MiB advisory ceiling in half. Only integer `dot` enters the state hash and `log.replay`. `int_dot` is not an operation name.

[schemas/bridge.schema.json](schemas/bridge.schema.json) is the outer-door schema. `query_state` takes `key`. `schedule_task` takes `id`, `title`, and `due_ms`. `bazel test //schemas:bridge_schema_parity_test` fails if an outer method starts with `inner_` or if the synthetic operator drops a schema operation.

The resolved modules are `platforms` 1.1.0, `rules_cc` 0.2.17, `rules_python` 1.7.0, and `rules_rust` 0.75.0.

```bash
cargo test --workspace
cargo test -p core-host
bazel test //...
bazel build //:core_build_layer2
bazel build //core:kernel
```

## In-process MCP

Layer 1 exposes one `rmcp` 3.14 engine in [core/src/mcp](core/src/mcp). The same kernel stands behind both doors. `open_inner_lock` is available only in process, to Layer 1 and the operator. `open_outer_gateway` serves the UI, the adapter, the bridge, and the foreign-function boundary. The outer door neither lists nor runs `inner_*` tools. A denied call remains in the MCP frame log and does not move the state hash. An accepted call is a kernel command, so `log.replay` reproduces it.

The HTTP gateway, `start_opt_in_http_gateway`, is compiled only with `--features http-gateway` or `bazel build //core:kernel --//bazel/flags:enable_http_mcp_gateway=True`. It stays disabled unless the process also sets `enabled` to true. HTTP callers receive the bridge token, which is read-only.
