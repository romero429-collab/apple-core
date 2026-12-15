# Apple assembly

Verified against Contract 1. Gemini's line "Rust + Mojo + Swift + Expo" is not the store build.

| Layer | What ships |
|---|---|
| 1 | The same Rust kernel as tag `v1`. |
| 2 | The synthetic operator, handshake `1`, as a static archive. Mojo is not loaded on device. |
| 6 | Swift calls the C ABI. The podspec passes `-force_load`. |
| 5 | A caller. Apple does not require Expo. The caller does not hold a boot token. |

`rules_apple` is not a module in this tree. No XCFramework is built here.
