//! The functions of the stand-in's table (`fake`): those a session calls, then those it can't do
//! without a driver, which fail.

use std::ffi::{c_char, c_int, c_void};
use std::ptr;

use super::{Context, FAILED, Fake, Job};
use crate::ffi::vpp::{self, PipelineParameter};
use crate::ffi::{
    self, ConfigAttrib, Id, Image, ImageFormat, STATUS_DECODING_ERROR, STATUS_SUCCESS, Status,
    attrib, entrypoint, rt_format,
};
use crate::sys::load::Functions;

fn fake<'a>(display: ffi::Display) -> &'a Fake {
    // SAFETY: every display with these functions has a `Fake` for its handle, never freed.
    unsafe { &*display.cast::<Fake>() }
}

fn status(failed: bool) -> Status {
    if failed { FAILED } else { STATUS_SUCCESS }
}
unsafe extern "C" fn terminate(d: ffi::Display) -> Status {
    let mut s = fake(d).state();
    s.call("terminate", 0);
    let left = s.contexts.len() + s.surfaces.len() + s.buffers.len() + s.configs.len();
    s.breaks(left > 0, format!("terminated with {left} things left"));
    s.terminated = true;
    STATUS_SUCCESS
}

unsafe extern "C" fn most(_: ffi::Display) -> c_int {
    1
}

unsafe extern "C" fn entrypoints(
    _: ffi::Display,
    _: i32,
    list: *mut i32,
    count: *mut c_int,
) -> Status {
    // SAFETY: the caller gives room for `most` entries, and a live count.
    unsafe {
        list.write(entrypoint::VIDEO_PROC);
        count.write(1);
    }
    STATUS_SUCCESS
}

unsafe extern "C" fn create_config(
    d: ffi::Display,
    _: i32,
    entrypoint: i32,
    attribs: *mut ConfigAttrib,
    count: c_int,
    out: *mut Id,
) -> Status {
    let mut s = fake(d).state();
    let id = s.id();
    if s.call("create config", id) {
        return FAILED;
    }
    for n in 0..count as usize {
        // SAFETY: the caller gives `count` attributes.
        let a = unsafe { attribs.add(n).read() };
        // As a driver was seen to, which writes 10 bits all the same.
        let ten = a.type_ == attrib::RT_FORMAT && a.value == rt_format::YUV420_10;
        if entrypoint == entrypoint::VIDEO_PROC && ten {
            return FAILED;
        }
    }
    s.configs.insert(id);
    // SAFETY: the caller gives a live ID to write.
    unsafe { out.write(id) };
    STATUS_SUCCESS
}

unsafe extern "C" fn destroy_config(d: ffi::Display, id: Id) -> Status {
    let mut s = fake(d).state();
    s.call("destroy config", id);
    let used = s.contexts.values().any(|c| c.config == id);
    let had = s.configs.remove(&id);
    s.breaks(used || !had, "a config destroyed under a context, or twice");
    STATUS_SUCCESS
}

unsafe extern "C" fn create_surfaces(
    d: ffi::Display,
    _: u32,
    _: u32,
    _: u32,
    out: *mut Id,
    count: u32,
    _: *mut c_void,
    _: u32,
) -> Status {
    let mut s = fake(d).state();
    if s.call("create surfaces", 0) {
        return FAILED;
    }
    for n in 0..count as usize {
        let id = s.id();
        s.surfaces.insert(id);
        // SAFETY: the caller gives room for `count` IDs.
        unsafe { out.add(n).write(id) };
    }
    STATUS_SUCCESS
}

unsafe extern "C" fn destroy_surfaces(d: ffi::Display, ids: *mut Id, count: c_int) -> Status {
    let mut s = fake(d).state();
    for n in 0..count as usize {
        // SAFETY: the caller gives `count` IDs.
        let id = unsafe { ids.add(n).read() };
        s.call("destroy surface", id);
        let used = s.contexts.values().any(|c| c.used.contains(&id));
        s.breaks(used, "a surface destroyed before a context that used it");
        let busy = (s.jobs.iter()).any(|j| j.surface == id || j.reads.contains(&id));
        s.breaks(busy, "a surface destroyed under a job");
        let had = s.surfaces.remove(&id);
        s.breaks(!had, "a surface destroyed twice");
    }
    STATUS_SUCCESS
}

unsafe extern "C" fn create_context(
    d: ffi::Display,
    config: Id,
    _: c_int,
    _: c_int,
    _: c_int,
    targets: *mut Id,
    count: c_int,
    out: *mut Id,
) -> Status {
    let mut s = fake(d).state();
    let id = s.id();
    if s.call("create context", id) {
        return FAILED;
    }
    // SAFETY: the caller gives `count` render targets, and a live ID to write.
    let used = unsafe {
        out.write(id);
        std::slice::from_raw_parts(targets, count as usize)
    };
    let used = used.iter().copied().collect();
    s.contexts.insert(id, Context { config, used });
    STATUS_SUCCESS
}

unsafe extern "C" fn destroy_context(d: ffi::Display, id: Id) -> Status {
    let mut s = fake(d).state();
    s.call("destroy context", id);
    let busy = s.jobs.iter().any(|j| j.context == id) || s.begun.contains_key(&id);
    s.breaks(busy, "a context destroyed under a job");
    let has = s.buffers.values().any(|b| b.0 == id);
    s.breaks(has, "a context destroyed before its buffers");
    let had = s.contexts.remove(&id).is_some();
    s.breaks(!had, "a context destroyed twice");
    STATUS_SUCCESS
}

unsafe extern "C" fn create_buffer(
    d: ffi::Display,
    context: Id,
    kind: i32,
    size: u32,
    count: u32,
    data: *mut c_void,
    out: *mut Id,
) -> Status {
    let mut s = fake(d).state();
    let id = s.id();
    if s.call("create buffer", id) {
        return FAILED;
    }
    let bytes = if data.is_null() {
        Vec::new()
    } else {
        // SAFETY: the caller gives `count` items of `size` bytes.
        unsafe { std::slice::from_raw_parts(data.cast::<u8>(), (size * count) as usize) }.to_vec()
    };
    s.buffers.insert(id, (context, kind, bytes));
    // SAFETY: the caller gives a live ID to write.
    unsafe { out.write(id) };
    STATUS_SUCCESS
}

unsafe extern "C" fn destroy_buffer(d: ffi::Display, id: Id) -> Status {
    let mut s = fake(d).state();
    s.call("destroy buffer", id);
    let busy = s.jobs.iter().any(|j| j.buffers.contains(&id));
    s.breaks(busy, "a buffer destroyed under a job");
    let had = s.buffers.remove(&id).is_some();
    s.breaks(!had, "a buffer destroyed twice");
    STATUS_SUCCESS
}

/// Maps nothing: a coded buffer of no segments.
unsafe extern "C" fn map_buffer(d: ffi::Display, id: Id, out: *mut *mut c_void) -> Status {
    fake(d).state().call("map buffer", id);
    // SAFETY: the caller gives a live pointer to write.
    unsafe { out.write(ptr::null_mut()) };
    STATUS_SUCCESS
}

unsafe extern "C" fn unmap_buffer(d: ffi::Display, id: Id) -> Status {
    fake(d).state().call("unmap buffer", id);
    STATUS_SUCCESS
}

unsafe extern "C" fn begin_picture(d: ffi::Display, context: Id, surface: Id) -> Status {
    let mut s = fake(d).state();
    s.call("begin picture", surface);
    let there = s.surfaces.contains(&surface);
    s.breaks(!there, "a picture begun on no surface");
    if let Some(c) = s.contexts.get_mut(&context) {
        c.used.insert(surface);
    }
    let job = Job {
        surface,
        context,
        buffers: Vec::new(),
        reads: Vec::new(),
    };
    s.begun.insert(context, job);
    drop(s);
    fake(d).hook("begin picture");
    STATUS_SUCCESS
}

unsafe extern "C" fn render_picture(
    d: ffi::Display,
    context: Id,
    ids: *mut Id,
    count: c_int,
) -> Status {
    let mut s = fake(d).state();
    // SAFETY: the caller gives `count` IDs.
    for &id in unsafe { std::slice::from_raw_parts(ids, count as usize) } {
        let Some((of, kind, bytes)) = s.buffers.get(&id).cloned() else {
            s.breaks(true, "a buffer that isn't there");
            continue;
        };
        s.breaks(of != context, "another context's buffer");
        let source = (kind == vpp::PIPELINE_PARAMETER).then(|| {
            // SAFETY: the buffer holds one such structure, copied from one; its pointers aren't
            // followed.
            let p = unsafe { bytes.as_ptr().cast::<PipelineParameter>().read_unaligned() };
            let colour = p.input_color_properties;
            let said = (colour.chroma_sample_location, colour.color_range);
            s.colours.push(said);
            p.surface
        });
        let there = source.is_none_or(|id| s.surfaces.contains(&id));
        s.breaks(!there, "a picture read from no surface of the display");
        if let (Some(source), Some(c)) = (source, s.contexts.get_mut(&context)) {
            c.used.insert(source);
        }
        if let Some(job) = s.begun.get_mut(&context) {
            job.buffers.push(id);
            job.reads.extend(source);
        }
    }
    status(s.call("render picture", context))
}

unsafe extern "C" fn end_picture(d: ffi::Display, context: Id) -> Status {
    let mut s = fake(d).state();
    s.call("end picture", context);
    if let Some(job) = s.begun.remove(&context) {
        s.wrote.insert(job.surface, context);
        s.jobs.push(job);
    }
    STATUS_SUCCESS
}

unsafe extern "C" fn sync_surface(d: ffi::Display, id: Id) -> Status {
    let context = {
        let mut s = fake(d).state();
        let context = s.wrote.get(&id).copied();
        let twice = context.is_some_and(|c| s.waited.contains(&c));
        s.breaks(twice, "two waits at once for jobs of one context");
        s.waited.extend(context);
        context
    };
    fake(d).hook("sync surface");
    let mut s = fake(d).state();
    if let Some(at) = s.waited.iter().position(|&c| Some(c) == context) {
        s.waited.remove(at);
    }
    s.call("sync surface", id);
    let there = s.surfaces.contains(&id);
    s.breaks(!there, "a wait for no surface");
    let begun = s.begun.values().any(|j| j.surface == id);
    s.breaks(begun, "a wait between a picture's beginning and its end");
    let gone = s
        .wrote
        .get(&id)
        .is_some_and(|c| !s.contexts.contains_key(c));
    s.breaks(gone, "a wait for a surface whose context is gone");
    let answer = s.answers.get(&id).copied().unwrap_or(STATUS_SUCCESS);
    if matches!(answer, STATUS_SUCCESS | STATUS_DECODING_ERROR) {
        s.jobs.retain(|j| j.surface != id);
    }
    answer
}

unsafe extern "C" fn no_display(_: c_int) -> ffi::Display {
    ptr::null_mut()
}

unsafe extern "C" fn no_callback(
    _: ffi::Display,
    _: Option<ffi::MessageCallback>,
    _: *mut c_void,
) -> Option<ffi::MessageCallback> {
    None
}

unsafe extern "C" fn no_start(_: ffi::Display, _: *mut c_int, _: *mut c_int) -> Status {
    FAILED
}

unsafe extern "C" fn no_vendor(_: ffi::Display) -> *const c_char {
    ptr::null()
}

unsafe extern "C" fn no_profiles(_: ffi::Display, _: *mut i32, _: *mut c_int) -> Status {
    FAILED
}

unsafe extern "C" fn no_attributes(
    _: ffi::Display,
    _: i32,
    _: i32,
    _: *mut ConfigAttrib,
    _: c_int,
) -> Status {
    FAILED
}

unsafe extern "C" fn no_formats(_: ffi::Display, _: *mut ImageFormat, _: *mut c_int) -> Status {
    FAILED
}

unsafe extern "C" fn no_image(
    _: ffi::Display,
    _: *mut ImageFormat,
    _: c_int,
    _: c_int,
    _: *mut Image,
) -> Status {
    FAILED
}

unsafe extern "C" fn no_derived(_: ffi::Display, _: Id, _: *mut Image) -> Status {
    FAILED
}

unsafe extern "C" fn no_destroyed(_: ffi::Display, _: Id) -> Status {
    FAILED
}

unsafe extern "C" fn no_get(
    _: ffi::Display,
    _: Id,
    _: c_int,
    _: c_int,
    _: u32,
    _: u32,
    _: Id,
) -> Status {
    FAILED
}

unsafe extern "C" fn no_put(
    _: ffi::Display,
    _: Id,
    _: Id,
    _: c_int,
    _: c_int,
    _: u32,
    _: u32,
    _: c_int,
    _: c_int,
    _: u32,
    _: u32,
) -> Status {
    FAILED
}

pub(super) const FUNCTIONS: Functions = Functions {
    get_display_drm: no_display,
    set_error_callback: no_callback,
    set_info_callback: no_callback,
    initialize: no_start,
    terminate,
    query_vendor_string: no_vendor,
    max_num_profiles: most,
    max_num_entrypoints: most,
    query_config_profiles: no_profiles,
    query_config_entrypoints: entrypoints,
    get_config_attributes: no_attributes,
    create_config,
    destroy_config,
    create_surfaces,
    destroy_surfaces,
    create_context,
    destroy_context,
    create_buffer,
    destroy_buffer,
    map_buffer,
    unmap_buffer,
    begin_picture,
    render_picture,
    end_picture,
    sync_surface,
    max_num_image_formats: most,
    query_image_formats: no_formats,
    create_image: no_image,
    derive_image: no_derived,
    destroy_image: no_destroyed,
    get_image: no_get,
    put_image: no_put,
};
