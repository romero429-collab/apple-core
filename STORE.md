# Apple store model

Shipping artifact: static archive.
Linker: `-force_load` in `adapters/expo-core-bridge/ios/CoreBuildBridge.podspec`.
Handshake: 1, synthetic. Any other code reroutes to the host. Native Mojo is not a handshake on this fork.
This tree does not build an XCFramework.
Mojo is not loaded on device.
