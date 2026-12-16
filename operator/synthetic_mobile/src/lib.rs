//! Synthetic Layer 2 for iOS and Android.
//! App Store Layer 2. Handshake code 1. A return of anything else is the host reroute.
//! `dot` is the only result Layer 1 will commit.
//! Float results are scaled by 10^5 and are not written into the state hash.
//! The arithmetic is portable on purpose. A Metal or NEON matmul would make
//! those integers depend on the device, and log.replay would diverge.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int};
use std::sync::atomic::{AtomicU32, AtomicU8, AtomicUsize, Ordering};

const MAX_MOBILE_ARENA_BYTES: usize = 128 * 1024 * 1024;
const MAX_DOT_LEN: usize = 64;

static ACTIVE_ARENA_BYTES: AtomicUsize = AtomicUsize::new(0);
static ARENA_CEILING: AtomicUsize = AtomicUsize::new(MAX_MOBILE_ARENA_BYTES);
static THERMAL_LEVEL: AtomicU8 = AtomicU8::new(0);
static AVAILABLE_MB: AtomicU32 = AtomicU32::new(2048);

/// `dot` is the kernel contract. The other names are advisory and are not committed.
pub const KERNEL_OPS: &[&str] = &[
    "dot",
    "vector_dot",
    "cosine_similarity",
    "matmul_q8",
    "stream_step",
];

#[no_mangle]
pub extern "C" fn core_build_plugin_handshake() -> i64 {
    1
}

#[no_mangle]
pub extern "C" fn core_build_update_device_pressure(thermal_level: u8, available_mb: u32) {
    THERMAL_LEVEL.store(thermal_level, Ordering::Relaxed);
    AVAILABLE_MB.store(available_mb, Ordering::Relaxed);
}

#[no_mangle]
#[allow(clippy::not_unsafe_ptr_arg_deref)]
pub extern "C" fn core_build_mojo_execute(
    kernel_op: *const c_char,
    input_json: *const c_char,
    output_buf: *mut c_char,
    output_buf_len: usize,
) -> c_int {
    if kernel_op.is_null() || input_json.is_null() || output_buf.is_null() || output_buf_len == 0 {
        return -1;
    }
    let op = unsafe { CStr::from_ptr(kernel_op) }.to_string_lossy();
    let input = unsafe { CStr::from_ptr(input_json) }.to_string_lossy();
    let payload = match run_kernel_op(&op, &input) {
        Ok(body) => body,
        Err(code) => format!(
            "{{\"status\":\"error\",\"engine\":\"synthetic_mojo_mobile\",\"code\":\"{code}\"}}"
        ),
    };
    let Ok(c_out) = CString::new(payload) else {
        return -2;
    };
    let bytes = c_out.as_bytes_with_nul();
    if bytes.len() > output_buf_len {
        return -3;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), output_buf as *mut u8, bytes.len());
    }
    0
}

fn backend_label() -> &'static str {
    #[cfg(feature = "backend-metal")]
    {
        return "metal";
    }
    #[cfg(feature = "backend-neon")]
    {
        return "neon";
    }
    #[cfg(not(any(feature = "backend-metal", feature = "backend-neon")))]
    {
        "portable"
    }
}

fn current_ceiling() -> Option<usize> {
    let thermal = THERMAL_LEVEL.load(Ordering::Relaxed);
    let avail = AVAILABLE_MB.load(Ordering::Relaxed);
    if thermal >= 3 || avail < 256 {
        return None;
    }
    let mut cap = MAX_MOBILE_ARENA_BYTES;
    if thermal >= 2 || avail < 512 {
        cap /= 2;
    }
    Some(cap.min(ARENA_CEILING.load(Ordering::SeqCst)))
}

fn reserve(bytes: usize, ceiling: usize) -> Result<(), &'static str> {
    let prev = ACTIVE_ARENA_BYTES.fetch_add(bytes, Ordering::SeqCst);
    if prev + bytes > ceiling {
        ACTIVE_ARENA_BYTES.fetch_sub(bytes, Ordering::SeqCst);
        Err("RESOURCE_THROTTLED")
    } else {
        Ok(())
    }
}

fn release(bytes: usize) {
    ACTIVE_ARENA_BYTES.fetch_sub(bytes, Ordering::SeqCst);
}

fn run_kernel_op(kernel_op: &str, input_json: &str) -> Result<String, &'static str> {
    if !KERNEL_OPS.contains(&kernel_op) {
        return Err("UNSUPPORTED_KERNEL_OP");
    }
    let ceiling = current_ceiling().ok_or("RESOURCE_THROTTLED")?;
    match kernel_op {
        "dot" => integer_dot(kernel_op, input_json, ceiling),
        "vector_dot" | "cosine_similarity" => float_pair(kernel_op, input_json, ceiling),
        "matmul_q8" => matmul(input_json, ceiling),
        "stream_step" => stream_step(input_json, ceiling),
        _ => Err("UNSUPPORTED_KERNEL_OP"),
    }
}

fn integer_dot(op: &str, input_json: &str, ceiling: usize) -> Result<String, &'static str> {
    let (a, b) = parse_pair(input_json)?;
    if a.len() != b.len() || a.is_empty() || a.len() > MAX_DOT_LEN {
        return Err("DIMENSION_MISMATCH");
    }
    let bytes = a.len() * std::mem::size_of::<f64>() * 2;
    reserve(bytes, ceiling)?;
    let value = match dot_i64(&a, &b) {
        Ok(value) => value,
        Err(code) => {
            release(bytes);
            return Err(code);
        }
    };
    release(bytes);
    Ok(format!(
        "{{\"status\":\"ok\",\"engine\":\"synthetic_mojo_mobile\",\"handshake_code\":1,\"kernel_op\":\"{op}\",\"value\":{value},\"backend\":\"{}\"}}",
        backend_label()
    ))
}

fn float_pair(op: &str, input_json: &str, ceiling: usize) -> Result<String, &'static str> {
    let (a, b) = parse_pair(input_json)?;
    if a.len() != b.len() || a.is_empty() || a.len() > MAX_DOT_LEN {
        return Err("DIMENSION_MISMATCH");
    }
    let bytes = a.len() * std::mem::size_of::<f64>() * 2;
    reserve(bytes, ceiling)?;
    let raw = if op == "vector_dot" {
        a.iter().zip(b.iter()).map(|(x, y)| x * y).sum()
    } else {
        cosine(&a, &b)
    };
    release(bytes);
    Ok(advisory(op, raw))
}

fn matmul(input_json: &str, ceiling: usize) -> Result<String, &'static str> {
    let rows = json_usize(input_json, "\"rows\"").ok_or("INVALID_INPUT_JSON")?;
    let cols = json_usize(input_json, "\"cols\"").ok_or("INVALID_INPUT_JSON")?;
    let inner = json_usize(input_json, "\"inner\"").ok_or("INVALID_INPUT_JSON")?;
    let lhs = array_after(input_json, "\"lhs\"").ok_or("INVALID_INPUT_JSON")?;
    let rhs = array_after(input_json, "\"rhs\"").ok_or("INVALID_INPUT_JSON")?;
    if rows == 0
        || cols == 0
        || inner == 0
        || rows > MAX_DOT_LEN
        || cols > MAX_DOT_LEN
        || inner > MAX_DOT_LEN
    {
        return Err("DIMENSION_MISMATCH");
    }
    if lhs.len() != rows * inner || rhs.len() != inner * cols {
        return Err("DIMENSION_MISMATCH");
    }
    let bytes = (lhs.len() + rhs.len() + rows * cols) * 4;
    reserve(bytes, ceiling)?;
    let mut scaled = Vec::with_capacity(rows * cols);
    for row in 0..rows {
        for col in 0..cols {
            let mut acc = 0.0;
            for k in 0..inner {
                acc += lhs[row * inner + k] * rhs[k * cols + col];
            }
            scaled.push(scale_1e5(acc));
        }
    }
    release(bytes);
    Ok(format!(
        "{{\"status\":\"ok\",\"engine\":\"synthetic_mojo_mobile\",\"handshake_code\":1,\"kernel_op\":\"matmul_q8\",\"scaled_1e5\":[{}],\"backend\":\"{}\"}}",
        join_i64(&scaled),
        backend_label()
    ))
}

fn stream_step(input_json: &str, ceiling: usize) -> Result<String, &'static str> {
    let step = json_i64(input_json, "\"step_index\"").ok_or("INVALID_INPUT_JSON")?;
    let prev = json_i64(input_json, "\"prev_checkpoint\"").ok_or("INVALID_INPUT_JSON")?;
    let window = array_after(input_json, "\"window_tokens\"").ok_or("INVALID_INPUT_JSON")?;
    if window.len() > MAX_DOT_LEN {
        return Err("WINDOW_TOO_LARGE");
    }
    let bytes = window.len() * std::mem::size_of::<i64>();
    reserve(bytes.max(1), ceiling)?;
    let mut acc = prev ^ step;
    for token in &window {
        if token.fract() != 0.0 {
            release(bytes.max(1));
            return Err("DOT_REQUIRES_INTEGERS");
        }
        acc = acc
            .wrapping_mul(1_099_511_628_211)
            .wrapping_add(*token as i64);
    }
    release(bytes.max(1));
    Ok(format!(
        "{{\"status\":\"ok\",\"engine\":\"synthetic_mojo_mobile\",\"handshake_code\":1,\"kernel_op\":\"stream_step\",\"checkpoint_i64\":{acc},\"backend\":\"{}\"}}",
        backend_label()
    ))
}

fn dot_i64(a: &[f64], b: &[f64]) -> Result<i64, &'static str> {
    let mut acc: i64 = 0;
    for (x, y) in a.iter().zip(b) {
        if x.fract() != 0.0 || y.fract() != 0.0 {
            return Err("DOT_REQUIRES_INTEGERS");
        }
        let xi = *x as i64;
        let yi = *y as i64;
        if xi as f64 != *x || yi as f64 != *y {
            return Err("DOT_REQUIRES_INTEGERS");
        }
        let product = xi.checked_mul(yi).ok_or("OVERFLOW")?;
        acc = acc.checked_add(product).ok_or("OVERFLOW")?;
    }
    Ok(acc)
}

fn cosine(a: &[f64], b: &[f64]) -> f64 {
    let dot: f64 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let norm_a = a.iter().map(|x| x * x).sum::<f64>().sqrt();
    let norm_b = b.iter().map(|y| y * y).sum::<f64>().sqrt();
    if norm_a == 0.0 || norm_b == 0.0 {
        0.0
    } else {
        dot / (norm_a * norm_b)
    }
}

fn scale_1e5(value: f64) -> i64 {
    (value * 100_000.0).round() as i64
}

fn advisory(op: &str, raw: f64) -> String {
    let scaled = scale_1e5(raw);
    let rounded = (scaled as f64) / 100_000.0;
    format!(
        "{{\"status\":\"ok\",\"engine\":\"synthetic_mojo_mobile\",\"handshake_code\":1,\"kernel_op\":\"{op}\",\"result_scaled_i64\":{scaled},\"result_canonical\":{rounded},\"scaled_1e5\":[{scaled}],\"backend\":\"{}\"}}",
        backend_label()
    )
}

fn join_i64(values: &[i64]) -> String {
    values
        .iter()
        .map(|value| value.to_string())
        .collect::<Vec<_>>()
        .join(",")
}

fn parse_pair(input: &str) -> Result<(Vec<f64>, Vec<f64>), &'static str> {
    let a = array_after(input, "\"a\"").ok_or("INVALID_INPUT_JSON")?;
    let b = array_after(input, "\"b\"").ok_or("INVALID_INPUT_JSON")?;
    Ok((a, b))
}

fn array_after(input: &str, key: &str) -> Option<Vec<f64>> {
    let start = input.find(key)? + key.len();
    let rest = &input[start..];
    let open = rest.find('[')?;
    let close = rest[open..].find(']')?;
    let body = &rest[open + 1..open + close];
    let mut out = Vec::new();
    for part in body.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        out.push(part.parse::<f64>().ok()?);
    }
    Some(out)
}

fn json_usize(input: &str, key: &str) -> Option<usize> {
    json_i64(input, key).and_then(|value| usize::try_from(value).ok())
}

fn json_i64(input: &str, key: &str) -> Option<i64> {
    let start = input.find(key)? + key.len();
    let rest = &input[start..];
    let colon = rest.find(':')?;
    let mut digits = String::new();
    for ch in rest[colon + 1..].chars() {
        if ch.is_ascii_digit() || (ch == '-' && digits.is_empty()) {
            digits.push(ch);
        } else if digits.is_empty() && ch.is_whitespace() {
            continue;
        } else {
            break;
        }
    }
    digits.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static GATE: Mutex<()> = Mutex::new(());

    fn exec(op: &str, input: &str) -> String {
        let op = CString::new(op).unwrap();
        let input = CString::new(input).unwrap();
        let mut buf = vec![0u8; 4096];
        let rc = core_build_mojo_execute(
            op.as_ptr(),
            input.as_ptr(),
            buf.as_mut_ptr() as *mut c_char,
            buf.len(),
        );
        assert_eq!(rc, 0);
        unsafe { CStr::from_ptr(buf.as_ptr() as *const c_char) }
            .to_str()
            .unwrap()
            .to_string()
    }

    #[test]
    fn handshake_returns_synthetic_code_one() {
        assert_eq!(core_build_plugin_handshake(), 1);
    }

    #[test]
    fn dot_is_the_integer_the_kernel_checks() {
        let _hold = GATE.lock().unwrap();
        core_build_update_device_pressure(0, 2048);
        let out = exec("dot", r#"{"a":[1,2],"b":[3,4]}"#);
        assert!(out.contains("\"value\":11"));
        assert!(out.contains("\"kernel_op\":\"dot\""));
        assert!(!out.contains("committable_int"));
    }

    #[test]
    fn cosine_is_quantized_and_not_a_kernel_commit() {
        let _hold = GATE.lock().unwrap();
        core_build_update_device_pressure(0, 2048);
        let out = exec(
            "cosine_similarity",
            r#"{"a":[1.0,2.0,3.0],"b":[1.0,2.0,3.0]}"#,
        );
        assert!(
            out.contains("\"result_scaled_i64\":100000"),
            "cosine output was {out}"
        );
        assert!(!out.contains("committable_int"));
        assert_eq!(KERNEL_OPS[0], "dot");
    }

    #[test]
    fn matmul_q8_is_scaled_and_not_committed() {
        let _hold = GATE.lock().unwrap();
        core_build_update_device_pressure(0, 2048);
        let out = exec(
            "matmul_q8",
            r#"{"rows":2,"cols":2,"inner":2,"lhs":[1.0,2.0,3.0,4.0],"rhs":[2.0,0.0,1.0,2.0]}"#,
        );
        assert!(
            out.contains("\"scaled_1e5\":[400000,400000,1000000,800000]"),
            "{out}"
        );
        assert!(!out.contains("committable_int"));
    }

    #[test]
    fn stream_step_is_deterministic_and_not_a_dot() {
        let _hold = GATE.lock().unwrap();
        core_build_update_device_pressure(0, 2048);
        let input = r#"{"step_index":1,"prev_checkpoint":7,"window_tokens":[3,4]}"#;
        let first = exec("stream_step", input);
        let second = exec("stream_step", input);
        assert_eq!(first, second);
        assert!(first.contains("checkpoint_i64"));
        assert!(!first.contains("committable_int"));
        let huge = exec(
            "stream_step",
            &format!(
                "{{\"step_index\":0,\"prev_checkpoint\":0,\"window_tokens\":[{}]}}",
                "1,".repeat(65).trim_end_matches(',')
            ),
        );
        assert!(huge.contains("WINDOW_TOO_LARGE"));
    }

    #[test]
    fn critical_thermal_throttles_before_the_os_kills_the_process() {
        let _hold = GATE.lock().unwrap();
        core_build_update_device_pressure(3, 128);
        let out = exec("vector_dot", r#"{"a":[1.0,2.0],"b":[3.0,4.0]}"#);
        assert!(out.contains("RESOURCE_THROTTLED"), "{out}");
        core_build_update_device_pressure(0, 2048);
        ACTIVE_ARENA_BYTES.store(0, Ordering::SeqCst);
    }

    #[test]
    fn arena_ceiling_returns_throttled() {
        let _hold = GATE.lock().unwrap();
        core_build_update_device_pressure(0, 2048);
        ARENA_CEILING.store(8, Ordering::SeqCst);
        let err = run_kernel_op("dot", r#"{"a":[1,2],"b":[3,4]}"#);
        ARENA_CEILING.store(MAX_MOBILE_ARENA_BYTES, Ordering::SeqCst);
        ACTIVE_ARENA_BYTES.store(0, Ordering::SeqCst);
        assert_eq!(err, Err("RESOURCE_THROTTLED"));
    }
}
