
use std::ffi::c_void;

pub mod engine;
pub mod systems;

use engine::UzrsEngine;

const DEFAULT_TICK_RATE: u32 = 35;

#[repr(C)]
pub struct UzrsEngineConfig {
    pub tick_rate: u32,
}

#[no_mangle]
pub extern "C" fn uzrs_engine_create(
    config: *const UzrsEngineConfig,
) -> *mut c_void {
    let tick_rate = if config.is_null() {
        DEFAULT_TICK_RATE
    } else {
        unsafe { (*config).tick_rate }
    };

    Box::into_raw(Box::new(UzrsEngine::new(tick_rate))) as *mut c_void
}

#[no_mangle]
pub extern "C" fn uzrs_engine_tick(handle: *mut c_void) -> bool {
    if handle.is_null() {
        return false;
    }

    let engine = unsafe { &*(handle as *const UzrsEngine) };
    engine.tick();

    true
}

#[no_mangle]
pub extern "C" fn uzrs_engine_get_tick_count(
    handle: *const c_void,
) -> u64 {
    if handle.is_null() {
        return 0;
    }

    let engine = unsafe { &*(handle as *const UzrsEngine) };
    engine.diagnostics.get_total_ticks()
}

#[no_mangle]
pub extern "C" fn uzrs_engine_get_tick_rate(
    handle: *const c_void,
) -> u32 {
    if handle.is_null() {
        return 0;
    }

    let engine = unsafe { &*(handle as *const UzrsEngine) };
    engine.tick_rate
}

#[no_mangle]
pub extern "C" fn uzrs_jobs_submit(
    handle: *const c_void,
    callback: Option<extern "C" fn(*mut c_void)>,
    user_data: *mut c_void,
) -> bool {
    if handle.is_null() {
        return false;
    }

    let Some(callback) = callback else {
        return false;
    };

    let engine = unsafe { &*(handle as *const UzrsEngine) };

    // Converte o ponteiro em um valor Send para transportar
    // o endereço até a thread responsável pelo job.
    let user_data = user_data as usize;

    engine.jobs.submit(move || {
        callback(user_data as *mut c_void);
    })
}

#[no_mangle]
pub extern "C" fn uzrs_jobs_wait_idle(handle: *const c_void) {
    if handle.is_null() {
        return;
    }

    let engine = unsafe { &*(handle as *const UzrsEngine) };
    engine.jobs.wait_idle();
}

#[no_mangle]
pub extern "C" fn uzrs_jobs_get_worker_count(
    handle: *const c_void,
) -> u32 {
    if handle.is_null() {
        return 0;
    }

    let engine = unsafe { &*(handle as *const UzrsEngine) };

    engine.jobs.worker_count().min(u32::MAX as usize) as u32
}

#[no_mangle]
pub extern "C" fn uzrs_engine_destroy(handle: *mut c_void) {
    if handle.is_null() {
        return;
    }

    unsafe {
        drop(Box::from_raw(handle as *mut UzrsEngine));
    }
}
