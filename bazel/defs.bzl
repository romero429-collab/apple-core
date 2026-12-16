"""App Store ruleset. Layer 2 is the synthetic operator, not Mojo.

Layer 1 is //core:kernel. This macro does not pass Layer 2 into that
crate's deps. The host links the two artifacts. Layer 1 still decides
the route.
"""

load("//bazel:mojo_gate.bzl", "synthetic_compute_layer")

def core_build_kernel(
        name,
        stub_hdrs,
        stub_srcs,
        bridge_hdrs,
        visibility = ["//visibility:public"]):
    """Synthetic Layer 2 plus the Layer 3 header.

    Args:
        name: Prefix for the generated targets.
        stub_hdrs: C header of the stub.
        stub_srcs: C stub. Handshake code 0.
        bridge_hdrs: JSON-over-FFI headers.
        visibility: Visibility of the public targets.
    """
    synthetic_compute_layer(
        name = name + "_layer2",
        stub_hdrs = stub_hdrs,
        stub_srcs = stub_srcs,
        visibility = visibility,
    )

    native.filegroup(
        name = name + "_bridge",
        srcs = bridge_hdrs,
        visibility = visibility,
    )
