use rr_kernel::key_hash;

#[test]
fn key_hash_is_stable_and_spreads_keys() {
    assert_eq!(key_hash(0, b"same"), key_hash(0, b"same"));
    assert_ne!(key_hash(0, b"same"), key_hash(1, b"same"));
    assert_ne!(key_hash(0, b"a"), key_hash(0, b"b"));

    let mut pages = [0usize; 256];
    let mut shards = [0usize; 16];
    for i in 0..4096u32 {
        let key = format!("key:{i:012}");
        let h = key_hash(0, key.as_bytes());
        pages[(h >> 32) as usize % 256] += 1;
        shards[h as usize % 16] += 1;
    }
    assert!(pages.iter().all(|&n| n < 128), "page skew: {pages:?}");
    assert!(shards.iter().all(|&n| n < 512), "shard skew: {shards:?}");
}
