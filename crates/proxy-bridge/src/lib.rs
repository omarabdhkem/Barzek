use std::ffi::{c_char, c_int};

static BACKEND: &[u8] = b"berberis/digitalis\0";

pub type HostCall = unsafe extern "C" fn(u64) -> i64;

#[unsafe(no_mangle)]
pub extern "C" fn oem_bridge_abi_version() -> u32 {
    1
}

#[unsafe(no_mangle)]
pub extern "C" fn oem_bridge_backend_name() -> *const c_char {
    BACKEND.as_ptr().cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn oem_bridge_call_i64(callback: Option<HostCall>, argument: u64) -> i64 {
    match callback {
        Some(callback) => unsafe { callback(argument) },
        None => -1,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn oem_bridge_status() -> c_int {
    0
}

#[cfg(test)]
mod tests {
    use super::{HostCall, oem_bridge_abi_version, oem_bridge_call_i64};

    unsafe extern "C" fn double(value: u64) -> i64 {
        (value * 2) as i64
    }

    #[test]
    fn exposes_version_and_forwards_callback() {
        let callback: HostCall = double;
        assert_eq!(oem_bridge_abi_version(), 1);
        assert_eq!(oem_bridge_call_i64(Some(callback), 21), 42);
        assert_eq!(oem_bridge_call_i64(None, 21), -1);
    }
}
