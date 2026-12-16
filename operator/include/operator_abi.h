/* App Store Layer 2 C ABI.
 * core_build_plugin_handshake:
 *   1  synthetic operator. The kernel routes the job to the operator.
 *   any other value, including 0, reroutes the job to the host.
 * There is no native Mojo handshake on this fork.
 * The iOS podspec passes -force_load so Xcode does not strip this archive.
 * core_build_mojo_execute is the historical symbol name. It returns a
 * candidate. Layer 1 commits it only when the integer matches the product
 * Layer 1 recomputes.
 */
#ifndef CORE_BUILD_OPERATOR_ABI_H
#define CORE_BUILD_OPERATOR_ABI_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define CORE_BUILD_HANDSHAKE_STUB 0
#define CORE_BUILD_HANDSHAKE_SYNTHETIC 1

int64_t core_build_plugin_handshake(void);

/* thermal_level: 0 nominal, 1 fair, 2 serious, 3 critical.
 * available_mb is what the OS reports as free. The synthetic operator
 * shrinks its ceiling from this. The stub ignores it.
 */
void core_build_update_device_pressure(uint8_t thermal_level, uint32_t available_mb);

int32_t core_build_mojo_execute(
    const char *kernel_op,
    const char *input_json,
    char *output_buf,
    size_t output_buf_len);

#ifdef __cplusplus
}
#endif

#endif
