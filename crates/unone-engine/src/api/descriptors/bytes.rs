//! The `api.bytes` descriptors, its byte views included. Their bindings are in
//! runtime/bindings/bytes.rs.

use super::{descriptor, parameter};
use crate::api::ApiDescriptor;

pub(super) fn descriptors() -> Vec<ApiDescriptor> {
    vec![
        descriptor(
            "bytes.freeze",
            "bytes",
            "Make a buffer read-only in place, for every reference to it (immutable bytes, 唯讀 buffer).",
            "When binary data such as a loaded table, map, palette or original image must never change again, or must be shared without handing out a writable alias.",
            "Freezing is permanent. If the owner must keep writing, give others bytes.snapshot instead. Reads need no API: use buffer.read* on the frozen buffer.",
            vec![parameter("data", "buffer", "The buffer to freeze")],
            "buffer: the same buffer, now read-only.",
            vec!["Every later write to this buffer fails"],
            "O(1), no copy. Reads keep the VM's buffer.read* fast path; buffer.write*, writestring, writebits, fill and copy into it fail with 'attempt to modify a readonly buffer'. Freezing a frozen buffer is a no-op.",
            vec!["BYTES_BUFFER_REQUIRED for a non-buffer", "attempt to modify a readonly buffer on any later write"],
            "local rom = api.bytes.freeze(buffer.fromstring(bytes))",
            vec!["bytes.snapshot", "bytes.isFrozen"],
        ),
        descriptor(
            "bytes.isFrozen",
            "bytes",
            "Report whether a buffer is read-only.",
            "When a module accepts either scratch or immutable data and must not write the latter.",
            "Do not use it to decide whether to copy before sharing; share bytes.snapshot, which is free for a whole frozen buffer.",
            vec![parameter("data", "buffer", "The buffer to inspect")],
            "boolean: true after bytes.freeze or for a bytes.snapshot result.",
            vec!["Read-only"],
            "Constant time.",
            vec!["BYTES_BUFFER_REQUIRED for a non-buffer"],
            "if not api.bytes.isFrozen(data) then data = api.bytes.snapshot(data) end",
            vec!["bytes.freeze", "bytes.snapshot"],
        ),
        descriptor(
            "bytes.snapshot",
            "bytes",
            "Copy a buffer range into a new read-only buffer, so the source can keep changing.",
            "When handing out data that its owner keeps writing, or keeping a stable copy of part of a buffer.",
            "To make data immutable without a copy, use bytes.freeze. To share a bounded range of frozen data without copying its payload, use bytes.span.",
            vec![
                parameter("data", "buffer", "The source buffer"),
                parameter("offset", "number?", "Start byte; defaults to 0"),
                parameter("length", "number?", "Byte count; defaults to the rest of the buffer"),
            ],
            "buffer: a frozen buffer with the copied bytes.",
            vec!["Allocate a new buffer unless the whole source is already frozen"],
            "A whole frozen buffer is returned as is, since nothing can change it. Later writes to a writable source do not affect the snapshot.",
            vec![
                "BYTES_BUFFER_REQUIRED for a non-buffer",
                "BYTES_ARGUMENTS_INVALID for nonfinite, fractional, coercive or extra arguments",
                "BYTES_RANGE_INVALID for a negative or out-of-range offset or length",
            ],
            "local stable = api.bytes.snapshot(scratch, 0, 64)",
            vec!["bytes.freeze", "bytes.isFrozen", "bytes.span", "bytes.equalsRange"],
        ),
    ]
}

/// The descriptor table for the `api.bytes` views (span, equals, equalsRange, yuv420ToRgba); order is catalogue order.
pub(super) fn views() -> Vec<ApiDescriptor> {
    vec![
        descriptor(
            "bytes.span",
            "bytes",
            "Create a bounded zero-copy readonly byte span over a frozen buffer (immutable bytes, 唯讀範圍).",
            "Share a subrange of binary data with independent read bounds and a safe lifetime, without copying its payload.",
            "A tiny span retains the whole backing. Use bytes.snapshot to detach a small copy; freeze or snapshot a mutable source first.",
            vec![
                parameter("data", "buffer", "Frozen root or span"),
                parameter("offset", "number", "Zero-based finite nonnegative integer byte offset"),
                parameter("length", "number", "Finite nonnegative integer byte count within this source's logical bounds"),
            ],
            "buffer: a frozen view whose buffer.len/read* bounds are exactly length.",
            vec!["Allocate a small VM-accounted view descriptor; retain the immutable backing"],
            "No payload copy. Nested spans retain the ultimate backing directly. Parent collection does not invalidate a child. Empty end spans are valid. No explicit disposal or writable alias is exposed.",
            vec!["BYTES_FROZEN_REQUIRED", "BYTES_BUFFER_REQUIRED", "BYTES_ARGUMENTS_INVALID", "BYTES_RANGE_INVALID"],
            "local header = api.bytes.span(rom, 16, 32)\nlocal word = buffer.readu32(header, 0)",
            vec!["bytes.freeze", "bytes.snapshot", "bytes.equalsRange"],
        ),
        descriptor(
            "bytes.equals",
            "bytes",
            "Compare two binary buffers or spans by their current contents without a temporary string.",
            "Validate immutable data or compare current mutable scratch bytes without buffer.readstring conversion.",
            "This is content equality, not identity, hashing, a positive memo or proof that mutable input will stay unchanged.",
            vec![
                parameter("left", "buffer", "First buffer or span; frozen or mutable"),
                parameter("right", "buffer", "Second buffer or span; frozen or mutable"),
            ],
            "boolean",
            vec!["No retained input, payload copy, temporary string or temporary span"],
            "Lengths and bytes are compared on every call. Mutable inputs may produce different results after a write. No simulation state is changed.",
            vec!["BYTES_BUFFER_REQUIRED", "BYTES_ARGUMENTS_INVALID"],
            "assert(api.bytes.equals(header, expected))",
            vec!["bytes.equalsRange", "bytes.span"],
        ),
        descriptor(
            "bytes.equalsRange",
            "bytes",
            "Compare two checked byte ranges directly, without copying or constructing a span.",
            "Perform repeated binary guards or parsers' range comparisons without buffer-to-string conversion.",
            "No cached success or caller readonly label replaces the current comparison. Freeze or snapshot data when callers need immutable ownership.",
            vec![
                parameter("left", "buffer", "First buffer or span"),
                parameter("leftOffset", "number", "Zero-based integer offset in left"),
                parameter("right", "buffer", "Second buffer or span"),
                parameter("rightOffset", "number", "Zero-based integer offset in right"),
                parameter("length", "number", "Integer byte count fitting both logical ranges"),
            ],
            "boolean",
            vec!["No retained input or temporary payload/view allocation"],
            "All offsets/counts validate before comparison. Exact-end zero-length comparisons are valid. Direct comparison observes current mutable contents on each invocation.",
            vec!["BYTES_BUFFER_REQUIRED", "BYTES_ARGUMENTS_INVALID", "BYTES_RANGE_INVALID"],
            "assert(api.bytes.equalsRange(rom, offset, expected, 0, buffer.len(expected)))",
            vec!["bytes.equals", "bytes.span", "bytes.snapshot"],
        ),
        descriptor(
            "bytes.yuv420ToRgba",
            "bytes",
            "Convert whole Y, U and V planes (4:2:0) into RGBA bytes.",
            "Decoded video pictures: a script pays for this conversion per pixel, and on the Web it is half of a picture's cost.",
            "BT.601 full range in 8.8 fixed point: R = Y + 359V/256, G = Y - (88U + 183V)/256, B = Y + 454U/256, with U and V less 128; alpha 255. Width and height must be even.",
            vec![
                parameter("y", "buffer", "Luma plane"),
                parameter("yStride", "number", "Bytes per luma row"),
                parameter("u", "buffer", "Cb plane"),
                parameter("v", "buffer", "Cr plane"),
                parameter("uvStride", "number", "Bytes per chroma row"),
                parameter("width", "number", "Pixels across"),
                parameter("height", "number", "Pixels down"),
                parameter("out", "buffer", "Exactly width * height * 4 bytes"),
            ],
            "nil",
            vec!["Writes out"],
            "All sizes validate before anything is written.",
            vec!["BYTES_RANGE_INVALID"],
            "api.bytes.yuv420ToRgba(y, 320, u, v, 160, 320, 352, rgba)",
            vec!["texture.set"],
        ),
    ]
}
