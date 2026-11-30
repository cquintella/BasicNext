use super::{
    ExecResult, OwnedText, RESULTS, bn_rt_exec_result_close, bn_rt_exec_result_retain,
    bn_rt_exec_result_stdout,
};

fn stored(text: &str) -> i64 {
    RESULTS
        .lock()
        .expect("results")
        .insert(
            ExecResult {
                return_code: 0,
                stdout: OwnedText::new(text.as_bytes()),
                stderr: OwnedText::new(b""),
                holders: 1,
            },
            usize::MAX,
        )
        .expect("insert")
}

/// The last of the holders frees the result; a close past the last
/// finds nothing (it was a double free on a raw pointer before).
#[test]
fn the_last_holder_frees_the_result_once() {
    let id = stored("out");
    let handle = id.cast_unsigned();
    assert_eq!(bn_rt_exec_result_retain(handle), 0);
    assert_eq!(bn_rt_exec_result_close(handle), 0);
    assert!(
        RESULTS.lock().expect("results").get(id).is_some(),
        "one holder left"
    );
    assert_eq!(bn_rt_exec_result_close(handle), 0);
    assert!(RESULTS.lock().expect("results").get(id).is_none());
    assert_eq!(
        bn_rt_exec_result_close(handle),
        0,
        "a stale close is harmless"
    );
}

/// Reading `Stdout` lends the same STRING each time: nothing is allocated
/// per read, and the result keeps its one reference.
#[test]
fn reading_stdout_lends_the_text_the_result_owns() {
    let id = stored("out");
    let handle = id.cast_unsigned();
    let first = bn_rt_exec_result_stdout(handle);
    assert_eq!(first, bn_rt_exec_result_stdout(handle));
    assert_eq!(crate::string::slice_from_raw(first), Some(&b"out"[..]));
    assert_eq!(bn_rt_exec_result_close(handle), 0);
}
