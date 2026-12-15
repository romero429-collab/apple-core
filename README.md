# The 6-Layer Core Build Architecture

The 6-Layer Core Build Architecture: a substrate-independent blueprint centering state, persistence, and zero-trust authority in a compiled Rust core, paired with Mojo compute, hermetic Bazel builds, an auditable JSON-over-FFI bridge, Expo/React UI, and thin native platform adapters—running from edge devices to multi-tenant server fleets.


This fork is the Apple store model. It is Contract 1 from tag `v1` (`a6f8203`) plus one build rule.

The shipping artifact is a static archive. The podspec passes `-force_load`, because Xcode strips a static archive when Swift never names the C symbols. Handshake `2` is not a store build: App Store does not allow this process to load a downloaded native library. Handshake `1` is the synthetic operator. `rules_apple` is still not loaded here, and this tree does not build an XCFramework.

The base repository stays [The-6-layer-core-build-architecture](https://github.com/romero429-collab/The-6-layer-core-build-architecture) at tag `v1`. Do not push this fork back onto that tag.

## Contract 1

This is the shareable surface. Another project depends on this repository and talks to `core-host`. It does not link a second kernel.

| Frozen | Rule |
|---|---|
| State | One kernel. SHA-256 of the canonical state. `log.replay` must match. |
| Commit | Only integer `dot`. Length 1..=64, equal lengths, overflow refused, recomputed by Layer 1. `[1,2]·[3,4]=11`. |
| Advisory | `vector_dot`, `cosine_similarity`, `matmul_q8`, `stream_step` run in the code-`1` library. They are not kernel ops. |
| Doors | `ui`, `adapter`, `host`, `operator` (advisory only), `pressure`, `mcp`. The client sends no `capability`, no `layer`, and no seed. |
| MCP | Outer door only. `query_state` and `schedule_task`. `inner_*` is `SECURITY_DENIED`. |
| Snapshot | `snapshot.export` and `snapshot.import` are host-door ops. The image has `schema`, `log`, and `state_hash`. It has no `seed_hex`. Import uses the seed already in the process and refuses a mismatch. |
| Handshake | `1` synthetic, completes `dot` on the operator route. `0` stub, job stays pending on the bridge. `2` is the desktop Mojo target and is not loaded by this process. |

Not in Contract 1: `candle-core`, `rules_apple`, an inner door on `core-host`, a runtime `dlopen` of Mojo, and a Layer 5 or Layer 6 application. Those callers are other repositories. They speak this contract.

```bash
cargo run -p core-host -- --handshake 1
cargo test -p core-host
cargo test --workspace
bazel test //...
```

## Specification

Yes—that is actually one of the cleanest advantages of keeping your 6-layer diagram and specification intact.

Because Layer 1 (Rust Core) holds all state, rules, persistence, and authority—and Layer 2 (Mojo / Operator) is strictly a subordinate compute layer governed by Rust—you don't need to redraw or alter the architecture at all. On mobile targets today, Layer 2 simply steps aside (or compiles as a no-op / feature-gated stub in Bazel) without breaking any downstream contracts:

- On iOS & Android today: Bazel compiles Layers 1, 3, 4, 5, and 6. Your Rust Core handles local logic, SQLite, scheduling, and rules directly, while any heavy on-device ML/speech/OCR is either handled by Rust crates or delegated over the JSON-over-FFI bridge to your Layer 6 Swift/Kotlin native adapters. Layer 2 (Mojo) sits dormant on the side with zero structural changes.
- On Linux, macOS, Desktop Workstations, & Server Fleets (and mobile once Modular ships ARM64 iOS/Android targets): Bazel turns the Layer 2 Mojo feature flag on, and your high-throughput AI compute, vector math, and simulation workloads plug straight into the exact same Rust Core boundary.

Treating Layer 2 as compile-time optional on mobile today and hot-pluggable as mobile toolchains catch up keeps your 6-layer standard 100% consistent across every repository, diagram, and deployment target.

## Layers

The diagram is unchanged. Slots 3, 4, and 5 are the three compile targets already named by this repository: the JSON-over-FFI bridge, the host that supplies the clock, and the Expo/React UI.

| # | Name | Holds state | This tree |
|---|---|---|---|
| 1 | Core | Yes. Rules, snapshot persistence, scheduling, authority. | `core/` |
| 2 | Operator (Mojo) | No. Subordinate compute. | `operator/stub.mojo` or `operator/operator.mojo` |
| 3 | Bridge | No. JSON-over-FFI. | `bridge/kernel.h`, `core/src/ffi.rs` |
| 4 | Host | No. Supplies `now_ms`. The core never reads a clock. | `host/clock.rs` |
| 5 | Ui | No. Expo/React. Cannot open the camera. Cannot grant. | `ui/client.ts` |
| 6 | Adapter | No. Swift/Kotlin. Camera and the other device scopes. | `adapter/` |

```text
Build(t) = L1 ⊗ L3 ⊗ L4 ⊗ L5 ⊗ L6 ⊗ (O if mojo(t) = on, else 1)
```

`1` is the stub: same request and result channel, linked implementation is `operator/stub.mojo`. The public type of the build does not change.

| Target | `mojo` | Heavy on-device work |
|---|---|---|
| iOS, Android today | off | Rust in Layer 1, or JSON-over-FFI into Layer 6 |
| Linux, macOS, workstation, server | on | Layer 2, called only by Layer 1 |
| Mobile after Modular ships ARM64 iOS/Android | on | Same Layer 1 boundary. The flag flips. Contracts do not. |

The stub must finish every call. A missing symbol, a panic, or a future that never resolves is a contract break. A result is data. Layer 1 accepts it only when it matches the value Layer 1 recomputes.

## Mobile handshake

Two probes, in order. The same value both times: `dot([1, 1], [1, 1]) = 2`. Layer 3 is not used until both have failed.

1. Device. The host runs the probe on the mobile device itself. A match routes later jobs to the operator and skips the plugin. A miss leaves the route `pending`.
2. Plugin. Tried only after the device miss. A registered `core_build_plugin_handshake` decides the backend: `2` is native Mojo, `1` is the synthetic mobile operator, `0` is the stub. With nothing registered, the JSON probe has to be 2 and the Mojo feature has to be linked. `1` and `2` both route to the operator. The state hash does not record which one. `0` fails.
3. Bridge. If the plugin also misses, Layer 1 routes the job through Layer 3. The bridge may complete it. The operator may not. The core still checks the integer product. Floats are not committed.

A job submitted while the route is `pending` is refused and no job is stored. Desktop skips both probes. The route is part of the state hash, so replay runs the two probes in the same order.

## Authority

Layer 1 is not a bus participant. An outer layer cannot grant. A capability is bound to the layer it was minted for. The UI token cannot open the camera; the adapter token can. A missing capability does not move the state hash. Object key order is not part of the state. Overflow is refused before a job exists. Replay of the command log reproduces the state hash. A snapshot round-trips, and a tampered snapshot is rejected. The same seed mints the same tokens. Due tasks follow the supplied `now_ms`, not a wall clock.

The durable image is that snapshot. Import recomputes the hash and rejects a mismatch, which is the check a SQLite row must pass before the core will treat the bytes as state. The core does not trust the file.

## Host

`core-host` is Layer 4. It boots the kernel, misses the device probe on purpose, then registers handshake `1` (synthetic) or `0` (stub). The boot line has no seed and no token. The client cannot pass `capability`. `compute.complete` is not a client op: on handshake `1` the process runs `dot` in the establishment and Layer 1 recomputes the product. On handshake `0` the job stays pending on the bridge. Advisory ops and pressure never enter the hash. The inner lock is not opened.

```bash
cargo run -p core-host -- --handshake 1
cargo test -p core-host
```

## Build

One Bazel ruleset, not a second plugin. `//bazel:defs.bzl` is the package. It compiles Layer 2 with `rules_mojo` on desktop and server, and [operator/synthetic_mobile](operator/synthetic_mobile) on iOS and Android. The C stub remains `//:core_build_layer2_mobile_stub`. It does not compile a second copy of Layer 1, and it does not put the Mojo library in the Rust crate's deps. The host links `//:core_build_layer2` beside `//core:kernel`.

That select is build time. The runtime sequence is unchanged: device probe, then the plugin, then the Layer 3 bridge. A host may register the C handshake from `//:core_build_layer2`. Code `2` is native Mojo. Code `1` is the synthetic operator. Code `0` fails the plugin stage even when the JSON probe is 2. If nothing is registered, the JSON probe is used, and only when the crate is built with `--features mojo`.

Layer 6 may call `core_build_update_device_pressure(thermal_level, available_mb)`. Thermal `3`, or fewer than 256 MiB free, returns `RESOURCE_THROTTLED` before the call runs. Thermal `2`, or fewer than 512 MiB free, cuts the 128 MiB ceiling in half. The master rule is Sector 2: only integer `dot` (`i64`, length 1..=64, equal lengths, overflow refused, recomputed by Layer 1) enters the state hash and `log.replay`. `matmul_q8`, `vector_dot`, `cosine_similarity`, and `stream_step` may run in the code-`1` library. They are not kernel ops. `int_dot` is not a name. `candle-core` is not a dependency. `rules_apple` is not a module.

[schemas/bridge.schema.json](schemas/bridge.schema.json) is the outer-door contract. `query_state` takes `key`. `schedule_task` takes `id`, `title`, and `due_ms`. `inner_*` is not in that list. `bazel test //schemas:bridge_schema_parity_test` fails if an outer method starts with `inner_` or if the synthetic operator and the Mojo file disagree on the op names.

The Layer 6 sources live in [adapters/expo-core-bridge](adapters/expo-core-bridge). They present a boot token to `core_mcp_dispatch`. An XCFramework is not built in this sandbox. `rules_apple` is not a module here, and there is no Xcode. The podspec is where `-force_load` belongs, so the iOS linker does not strip the C symbols. The Android page-aligned shared object is `//operator/synthetic_mobile:synthetic_layer2_android`.

## In-process MCP

Layer 1 exposes one `rmcp` 3.14 engine in [core/src/mcp](core/src/mcp), with two doors over the same kernel. `open_inner_lock` is Layer 1 and the operator, in-process only. `open_outer_gateway` is the UI, the adapter, the bridge, and FFI. The outer door does not list `inner_*` tools, and calling one by name is `SECURITY_DENIED` even if the presented token would have been allowed to write on the bus. FFI is always the outer door. There is no origin code that mints a scope. A denied call stays in the MCP frame log and does not move the state hash. An accepted call is a kernel command, so `log.replay` reproduces it.

The Layer 4 HTTP gateway is `start_opt_in_http_gateway`. `enabled` defaults to `false`. The socket is compiled only with `--features http-gateway` or `bazel build //core:kernel --//bazel/flags:enable_http_mcp_gateway=True`. HTTP callers get the bridge token, which is read-only.

```bash
cargo test
cargo test -p core-host
cargo test --features mojo
bazel test //operator/synthetic_mobile:synthetic_layer2_test
bazel test //schemas:bridge_schema_parity_test
bazel build //:core_build_layer2_mobile_stub
bazel build //operator/synthetic_mobile:synthetic_layer2
bazel build //operator/synthetic_mobile:synthetic_layer2_android
bazel build //core:kernel
```

`--features mojo` does not move the acceptance check. The feature is off unless you pass it. iOS and Android do not use it. They link `//operator/synthetic_mobile:synthetic_layer2` through the Bazel select. The resolved modules are `platforms` 1.1.0, `rules_cc` 0.2.17, `rules_python` 1.7.0, `rules_mojo` 0.8.0, and `rules_rust` 0.75.0.
