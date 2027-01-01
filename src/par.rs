//! Minimal data parallelism on the standard library's scoped threads.

/// Splits `data` into one block per CPU core and runs `f(first_item, block)` on
/// each in parallel. Blocks always hold whole items of `item` elements.
pub fn chunks_mut<T: Send>(data: &mut [T], item: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    let items = data.len() / item;
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(32);
    if threads < 2 || items < 2048 {
        f(0, data);
        return;
    }
    let per = items.div_ceil(threads);
    std::thread::scope(|s| {
        for (i, block) in data.chunks_mut(per * item).enumerate() {
            let f = &f;
            s.spawn(move || f(i * per, block));
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn visits_every_item_once_with_correct_offset() {
        let mut v = vec![0usize; 3 * 10_007];
        super::chunks_mut(&mut v, 3, |start, block| {
            for (i, p) in block.chunks_exact_mut(3).enumerate() {
                p.fill(start + i + 1);
            }
        });
        assert!(v.iter().enumerate().all(|(i, x)| *x == i / 3 + 1));
    }
}
