use super::bn_rt_stack_check;

#[test]
fn a_shallow_frame_passes_and_the_stack_end_trips() {
    let marker = 0_u8;
    assert_eq!(bn_rt_stack_check(std::ptr::addr_of!(marker), 0), 0);
    if super::stack_low().is_some() {
        let frame = std::ptr::addr_of!(marker);
        assert_eq!(bn_rt_stack_check(frame, 1 << 40), 1);
        assert_eq!(bn_rt_stack_check(frame, usize::MAX), 1);
        assert_eq!(bn_rt_stack_check(std::ptr::null(), 0), 1);
    }
}
