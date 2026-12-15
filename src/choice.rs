pub fn pick(tiers: &[(u32, u64)], height: u32) -> Option<usize> {
    tiers
        .iter()
        .enumerate()
        .filter(|(_, t)| height == 0 || height == t.0)
        .max_by_key(|(_, t)| **t)
        .map(|(i, _)| i)
}
#[test]
fn manual_and_auto() {
    let t = [(360, 40), (576, 80)];
    assert_eq!(pick(&t, 0), Some(1));
    assert_eq!(pick(&t, 360), Some(0));
    assert_eq!(pick(&t, 720), None);
}
