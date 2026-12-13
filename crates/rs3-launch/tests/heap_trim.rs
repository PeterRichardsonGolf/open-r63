//! glibc gave the heap's top back to the OS after each frame's frees and took it again the next
//! frame (`sbrk` from `__default_morecore` was 2-3% of the game thread in our profile,
//! under the draw list's per-frame drop). [`rs3_launch::keep_heap`] keeps it. Runs on the main
//! thread (no harness), as the game loop does: the main arena is the one `sbrk` grows.

fn main() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        assert!(rs3_launch::keep_heap(), "glibc refused the settings");
        let blocks: Vec<Box<[u8]>> = (0..32_000).map(|_| vec![1u8; 1000].into_boxed_slice()).collect();
        let peak = unsafe { libc::sbrk(0) } as usize;
        drop(blocks);
        let after = unsafe { libc::sbrk(0) } as usize;
        assert_eq!(after, peak, "freeing {} KB at the heap's top gave it back to the OS", 32_000);
        println!("heap_trim: ok");
    }
}
