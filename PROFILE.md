# App Store assembly

Verified against Contract 1, tag `v1`. iOS and the other stores are not one profile.

| Layer | What this repository builds |
|---|---|
| 1 | The Rust kernel, with handshake `2` removed. Synthetic `1` routes to the operator. Anything else reroutes to the host. |
| 2 | `//operator/synthetic_mobile:synthetic_layer2`, a static archive. Handshake `1`. Mojo is not a Bazel target. |
| 3 | `bridge/kernel.h` and the outer door. The bridge does not complete a job. |
| 4 | `core-host`. It registers handshake `1` or `0`. |
| 5 | A caller. It sends door lines and does not hold a token. |
| 6 | Swift through [adapters/expo-core-bridge/ios](adapters/expo-core-bridge/ios). The podspec passes `-force_load`. Not Kotlin. |

Play is not this profile. It uses `android-core`. Vega uses `amazon-core`. The synthetic operator is the compute seat: integer `dot` is the only committed result, and Layer 1 recomputes it. The advisory ops stay outside the hash. That is not Mojo's compiler and not Mojo's throughput. `rules_apple` is not a module. This tree does not build an XCFramework.
