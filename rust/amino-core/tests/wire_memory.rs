//! Reading records in the binary form takes memory in proportion to what the records give, not to every field the
//! schema could nest: a schema with many optional fields of one wide struct, and records that give none of them, must
//! not make `Engine::load_wire` reserve a slot for each field of each of those structs.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use amino_core::Engine;

struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn grew(by: usize) {
    let live = LIVE.fetch_add(by, Ordering::SeqCst) + by;
    PEAK.fetch_max(live, Ordering::SeqCst);
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            grew(layout.size());
        }
        p
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        LIVE.fetch_sub(layout.size(), Ordering::SeqCst);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let p = unsafe { System.realloc(ptr, layout, new_size) };
        if !p.is_null() {
            LIVE.fetch_sub(layout.size(), Ordering::SeqCst);
            grew(new_size);
        }
        p
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

#[test]
fn sparse_records_of_a_wide_schema_take_little_memory_to_read() {
    let width = 300;
    let wide: Vec<String> = (0..width).map(|i| format!("g{i}: Int?")).collect();
    let tops: Vec<String> = (0..width).map(|i| format!("f{i}: Wide?")).collect();
    let schema = format!("struct Wide {{ {} }}\n{}\nname: Str?", wide.join(", "), tops.join("\n"));
    let engine = Engine::builder(&schema).build().unwrap();
    let name = (engine.schema().fields.len() - 1) as u32;
    let records = 100u32;
    let mut data = records.to_le_bytes().to_vec();
    for _ in 0..records {
        data.extend_from_slice(&[10, 1, 0, 0, 0]);
        data.extend_from_slice(&name.to_le_bytes());
        data.extend_from_slice(&[5, 1, 0, 0, 0, b'a']);
    }

    let before = LIVE.load(Ordering::SeqCst);
    PEAK.store(before, Ordering::SeqCst);
    let loaded = engine.load_wire(&data).unwrap();
    let kept = LIVE.load(Ordering::SeqCst) - before;
    let transient = PEAK.load(Ordering::SeqCst) - before - kept;

    assert!(loaded.reports().iter().all(|r| r.as_ref().is_ok_and(Vec::is_empty)));
    assert!(transient < 64 * 1024, "reading took {transient} bytes beyond the {kept} bytes of records it kept");
}
