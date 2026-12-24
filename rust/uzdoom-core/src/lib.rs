
use std::ffi::c_void;

const DEFAULT_TICK_RATE: u32 = 35;

#[repr(C)]
pub struct UzrsEngineConfig {
    pub tick_rate: u32,
}

pub struct UzrsEngine {
    tick_rate: u32,
    tick_count: u64,
    initialized: bool,
}

impl UzrsEngine {
    fn new(config: &UzrsEngineConfig) -> Self {
        Self {
            tick_rate: match config.tick_rate {
                0 => DEFAULT_TICK_RATE,
                rate => rate.clamp(1, 1000),
            },
            tick_count: 0,
            initialized: true,
        }
    }
}

#[no_mangle]
pub extern "C" fn uzrs_engine_create(
    config: *const UzrsEngineConfig,
) -> *mut c_void {
    let default_config = UzrsEngineConfig {
        tick_rate: DEFAULT_TICK_RATE,
    };

    let config = if config.is_null() {
        &default_config
    } else {
        unsafe { &*config }
    };

    let engine = Box::new(UzrsEngine::new(config));

    Box::into_raw(engine) as *mut c_void
}

#[no_mangle]
pub extern "C" fn uzrs_engine_tick(
    handle: *mut c_void,
) -> bool {
    if handle.is_null() {
        return false;
    }

    let engine = unsafe {
        &mut *(handle as *mut UzrsEngine)
    };

    if !engine.initialized {
        return false;
    }

    engine.tick_count += 1;

    true
}

#[no_mangle]
pub extern "C" fn uzrs_engine_get_tick_count(
    handle: *const c_void,
) -> u64 {
    if handle.is_null() {
        return 0;
    }

    let engine = unsafe {
        &*(handle as *const UzrsEngine)
    };

    engine.tick_count
}

#[no_mangle]
pub extern "C" fn uzrs_engine_get_tick_rate(
    handle: *const c_void,
) -> u32 {
    if handle.is_null() {
        return 0;
    }

    let engine = unsafe {
        &*(handle as *const UzrsEngine)
    };

    engine.tick_rate
}

#[no_mangle]
pub extern "C" fn uzrs_engine_destroy(
    handle: *mut c_void,
) {
    if handle.is_null() {
        return;
    }

    unsafe {
        drop(Box::from_raw(handle as *mut UzrsEngine));
    }
}
