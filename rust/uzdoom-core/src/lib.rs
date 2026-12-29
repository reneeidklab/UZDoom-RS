use std::ffi::c_void;

pub mod engine;
pub mod systems;

use engine::UzrsEngine;
use systems::jobs::{JobGroup, JobPriority};
use systems::dependencies::JobHandle;
use std::slice;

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
pub extern "C" fn uzrs_jobs_submit_with_priority(
    handle: *const c_void,
    priority: u32,
    callback: Option<extern "C" fn(*mut c_void)>,
    user_data: *mut c_void,
) -> bool {
    if handle.is_null() {
        return false;
    }

    let Some(callback) = callback else {
        return false;
    };

    let priority = match priority {
        0 => JobPriority::High,
        1 => JobPriority::Normal,
        2 => JobPriority::Low,
        _ => return false,
    };

    let engine = unsafe { &*(handle as *const UzrsEngine) };
    let user_data = user_data as usize;

    engine.jobs.submit_with_priority(priority, move || {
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

#[no_mangle]
pub extern "C" fn uzrs_job_group_create() -> *mut c_void {
    Box::into_raw(Box::new(JobGroup::new())) as *mut c_void
}

#[no_mangle]
pub extern "C" fn uzrs_job_group_destroy(group: *mut c_void) {
    if group.is_null() {
        return;
    }

    unsafe {
        drop(Box::from_raw(group as *mut JobGroup));
    }
}

#[no_mangle]
pub extern "C" fn uzrs_job_group_wait(group: *const c_void) {
    if group.is_null() {
        return;
    }

    let group = unsafe { &*(group as *const JobGroup) };
    group.wait();
}

#[no_mangle]
pub extern "C" fn uzrs_job_group_get_pending(
    group: *const c_void,
) -> u64 {
    if group.is_null() {
        return 0;
    }

    let group = unsafe { &*(group as *const JobGroup) };

    group.pending_jobs().min(u64::MAX as usize) as u64
}

#[no_mangle]
pub extern "C" fn uzrs_jobs_submit_to_group(
    handle: *const c_void,
    group: *const c_void,
    priority: u32,
    callback: Option<extern "C" fn(*mut c_void)>,
    user_data: *mut c_void,
) -> bool {
    if handle.is_null() || group.is_null() {
        return false;
    }

    let Some(callback) = callback else {
        return false;
    };

    let priority = match priority {
        0 => JobPriority::High,
        1 => JobPriority::Normal,
        2 => JobPriority::Low,
        _ => return false,
    };

    let engine = unsafe { &*(handle as *const UzrsEngine) };
    let group = unsafe { &*(group as *const JobGroup) };

    let user_data = user_data as usize;

    engine.jobs.submit_to_group_with_priority(
        group,
        priority,
        move || {
            callback(user_data as *mut c_void);
        },
    )
}

fn parse_job_priority(priority: u32) -> Option<JobPriority> {
    match priority {
        0 => Some(JobPriority::High),
        1 => Some(JobPriority::Normal),
        2 => Some(JobPriority::Low),
        _ => None,
    }
}

#[no_mangle]
pub extern "C" fn uzrs_jobs_submit_with_handle(
    handle: *const c_void,
    priority: u32,
    callback: Option<extern "C" fn(*mut c_void)>,
    user_data: *mut c_void,
) -> *mut c_void {
    if handle.is_null() {
        return std::ptr::null_mut();
    }

    let Some(callback) = callback else {
        return std::ptr::null_mut();
    };

    let Some(priority) = parse_job_priority(priority) else {
        return std::ptr::null_mut();
    };

    let engine = unsafe { &*(handle as *const UzrsEngine) };
    let user_data = user_data as usize;

    let Some(job_handle) = engine.jobs.submit_with_handle(
        priority,
        move || {
            callback(user_data as *mut c_void);
        },
    ) else {
        return std::ptr::null_mut();
    };

    Box::into_raw(Box::new(job_handle)) as *mut c_void
}

#[no_mangle]
pub extern "C" fn uzrs_jobs_submit_after(
    handle: *const c_void,
    dependency: *const c_void,
    priority: u32,
    callback: Option<extern "C" fn(*mut c_void)>,
    user_data: *mut c_void,
) -> *mut c_void {
    if handle.is_null() || dependency.is_null() {
        return std::ptr::null_mut();
    }

    let Some(callback) = callback else {
        return std::ptr::null_mut();
    };

    let Some(priority) = parse_job_priority(priority) else {
        return std::ptr::null_mut();
    };

    let engine = unsafe { &*(handle as *const UzrsEngine) };
    let dependency = unsafe { &*(dependency as *const JobHandle) };

    let user_data = user_data as usize;

    let Some(job_handle) = engine.jobs.submit_after(
        dependency,
        priority,
        move || {
            callback(user_data as *mut c_void);
        },
    ) else {
        return std::ptr::null_mut();
    };

    Box::into_raw(Box::new(job_handle)) as *mut c_void
}

#[no_mangle]
pub extern "C" fn uzrs_jobs_submit_after_all(
    handle: *const c_void,
    dependencies: *const *const c_void,
    dependency_count: u32,
    priority: u32,
    callback: Option<extern "C" fn(*mut c_void)>,
    user_data: *mut c_void,
) -> *mut c_void {
    if handle.is_null() {
        return std::ptr::null_mut();
    }

    if dependency_count > 0 && dependencies.is_null() {
        return std::ptr::null_mut();
    }

    let Some(callback) = callback else {
        return std::ptr::null_mut();
    };

    let Some(priority) = parse_job_priority(priority) else {
        return std::ptr::null_mut();
    };

    let engine = unsafe { &*(handle as *const UzrsEngine) };

    let dependency_ptrs = if dependency_count == 0 {
        &[]
    } else {
        unsafe {
            slice::from_raw_parts(
                dependencies,
                dependency_count as usize,
            )
        }
    };

    let mut dependency_handles = Vec::with_capacity(dependency_ptrs.len());

    for &dependency_ptr in dependency_ptrs {
        if dependency_ptr.is_null() {
            return std::ptr::null_mut();
        }

        let dependency = unsafe {
            &*(dependency_ptr as *const JobHandle)
        };

        dependency_handles.push(dependency.clone());
    }

    let user_data = user_data as usize;

    let Some(job_handle) = engine.jobs.submit_after_all(
        &dependency_handles,
        priority,
        move || {
            callback(user_data as *mut c_void);
        },
    ) else {
        return std::ptr::null_mut();
    };

    Box::into_raw(Box::new(job_handle)) as *mut c_void
}

#[no_mangle]
pub extern "C" fn uzrs_job_handle_is_completed(
    job: *const c_void,
) -> bool {
    if job.is_null() {
        return false;
    }

    let job = unsafe { &*(job as *const JobHandle) };

    job.is_completed()
}

#[no_mangle]
pub extern "C" fn uzrs_job_handle_wait(
    job: *const c_void,
) {
    if job.is_null() {
        return;
    }

    let job = unsafe { &*(job as *const JobHandle) };

    job.wait();
}

#[no_mangle]
pub extern "C" fn uzrs_job_handle_destroy(
    job: *mut c_void,
) {
    if job.is_null() {
        return;
    }

    unsafe {
        drop(Box::from_raw(job as *mut JobHandle));
    }
}

#[no_mangle]
pub extern "C" fn uzrs_engine_begin_tick(handle: *const c_void) {
    if handle.is_null() {
        return;
    }

    let engine = unsafe { &*(handle as *const UzrsEngine) };
    engine.begin_tick();
}

#[no_mangle]
pub extern "C" fn uzrs_engine_end_tick(handle: *const c_void) {
    if handle.is_null() {
        return;
    }

    let engine = unsafe { &*(handle as *const UzrsEngine) };
    engine.end_tick();
}

#[repr(C)]
pub struct UzrsTickStatistics {
    pub last_ns: u64,
    pub average_ns: u64,
    pub min_ns: u64,
    pub max_ns: u64,
    pub samples: u64,
}

#[no_mangle]
pub extern "C" fn uzrs_engine_get_tick_statistics(
    handle: *const c_void,
    output: *mut UzrsTickStatistics,
) -> bool {
    if handle.is_null() || output.is_null() {
        return false;
    }

    let engine = unsafe { &*(handle as *const UzrsEngine) };
    let stats = engine.diagnostics.get_tick_statistics();

    unsafe {
        *output = UzrsTickStatistics {
            last_ns: stats.last_ns,
            average_ns: stats.average_ns,
            min_ns: stats.min_ns,
            max_ns: stats.max_ns,
            samples: stats.samples as u64,
        };
    }

    true
}
