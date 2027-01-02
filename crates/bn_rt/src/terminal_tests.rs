use super::{KITTY_QUERY_MAX_BYTES, STDIN_CHUNK_BYTES, probe_room};

#[test]
fn kitty_terminal_safety_the_probe_reads_within_its_budget() {
    let mut chunk = [0_u8; STDIN_CHUNK_BYTES];
    for received in 0..=KITTY_QUERY_MAX_BYTES + STDIN_CHUNK_BYTES {
        let room = probe_room(&mut chunk, received).len();
        let left = KITTY_QUERY_MAX_BYTES.saturating_sub(received);
        assert_eq!(room, left.min(STDIN_CHUNK_BYTES), "{received} received");
    }
}
