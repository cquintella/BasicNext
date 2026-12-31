use super::{
    Row, bn_rt_vector_dimensions, bn_rt_vector_gather, bn_rt_vector_nest, bn_rt_vector_store,
};

const DIMENSIONS: [u32; 2] = [2, 3];
const EMPTY: Row = Row {
    elements: std::ptr::null_mut(),
    length: 0,
};

/// Links `rows` and `leaves` as a 2×3 vector of `i64`, copying `source`.
fn nest(rows: &mut [Row; 2], leaves: &mut [i64; 6], source: *const Row) {
    bn_rt_vector_nest(
        rows.as_mut_ptr().cast(),
        leaves.as_mut_ptr().cast(),
        source,
        DIMENSIONS.as_ptr(),
        2,
        8,
    );
}

#[test]
fn rows_point_into_their_own_storage() {
    let (mut rows, mut leaves) = ([EMPTY; 2], [1, 2, 3, 4, 5, 6]);
    nest(&mut rows, &mut leaves, std::ptr::null());
    assert_eq!(rows[0].length, 3);
    assert_eq!(rows[1].elements.cast_const(), leaves[3..].as_ptr().cast());
    assert_eq!(leaves, [1, 2, 3, 4, 5, 6]);
}

#[test]
fn a_copy_takes_the_elements_not_the_rows() {
    let (mut source_rows, mut source_leaves) = ([EMPTY; 2], [1, 2, 3, 4, 5, 6]);
    nest(&mut source_rows, &mut source_leaves, std::ptr::null());
    let (mut rows, mut leaves) = ([EMPTY; 2], [0; 6]);
    nest(&mut rows, &mut leaves, source_rows.as_ptr().cast());
    assert_eq!(leaves, [1, 2, 3, 4, 5, 6]);
    assert_eq!(rows[0].elements.cast_const(), leaves.as_ptr().cast());
    assert_ne!(rows[0].elements, source_rows[0].elements);
}

#[test]
fn copying_a_vector_onto_itself_keeps_it() {
    let (mut rows, mut leaves) = ([EMPTY; 2], [1, 2, 3, 4, 5, 6]);
    nest(&mut rows, &mut leaves, std::ptr::null());
    let own = rows.as_ptr().cast();
    nest(&mut rows, &mut leaves, own);
    assert_eq!(leaves, [1, 2, 3, 4, 5, 6]);
}

#[test]
fn three_dimensions_link_every_level() {
    let dimensions = [2_u32, 2, 2];
    let mut rows = [EMPTY; 6];
    let mut leaves = [0_i32; 8];
    bn_rt_vector_nest(
        rows.as_mut_ptr().cast(),
        leaves.as_mut_ptr().cast(),
        std::ptr::null(),
        dimensions.as_ptr(),
        3,
        4,
    );
    assert_eq!(rows[1].elements.cast_const(), rows[4..].as_ptr().cast());
    assert_eq!(rows[5].elements.cast_const(), leaves[6..].as_ptr().cast());
}

#[test]
fn null_pointers_and_overflowing_dimensions_are_rejected_safely() {
    let mut rows = [EMPTY; 2];
    let mut leaves = [1_i64, 2, 3, 4, 5, 6];
    bn_rt_vector_nest(
        std::ptr::null_mut(),
        leaves.as_mut_ptr().cast(),
        std::ptr::null(),
        DIMENSIONS.as_ptr(),
        2,
        8,
    );
    bn_rt_vector_nest(
        rows.as_mut_ptr().cast(),
        std::ptr::null_mut(),
        std::ptr::null(),
        DIMENSIONS.as_ptr(),
        2,
        8,
    );
    assert!(rows[0].elements.is_null());

    let huge_dims = [u32::MAX, u32::MAX];
    bn_rt_vector_nest(
        rows.as_mut_ptr().cast(),
        leaves.as_mut_ptr().cast(),
        std::ptr::null(),
        huge_dims.as_ptr(),
        2,
        usize::MAX as u64,
    );
    assert!(rows[0].elements.is_null());
}

#[test]
#[allow(clippy::cast_ptr_alignment)] // Intentionally constructs a misaligned pointer to test rejection.
fn arc_audit_abi_vector_nest_rejects_unaligned_and_i32_overflow() {
    let mut raw_buf = [0_u8; 64];
    let unaligned_rows = raw_buf.as_mut_ptr().wrapping_add(1).cast::<Row>();
    let dims = [2_u32, 2_u32];
    bn_rt_vector_nest(
        unaligned_rows,
        raw_buf.as_mut_ptr(),
        std::ptr::null(),
        dims.as_ptr(),
        2,
        4,
    );
    let mut rows = [Row {
        elements: std::ptr::null_mut(),
        length: 0,
    }; 4];
    let huge_dims = [2_u32, u32::MAX];
    bn_rt_vector_nest(
        rows.as_mut_ptr(),
        raw_buf.as_mut_ptr(),
        std::ptr::null(),
        huge_dims.as_ptr(),
        2,
        4,
    );
    assert_eq!(rows[0].length, 0);
}

#[test]
fn the_dimensions_are_read_from_the_first_rows() {
    let shape = [2_u32, 3, 2];
    let mut rows = [EMPTY; 8];
    let mut leaves = [0_i32; 12];
    let (table, elements) = (rows.as_mut_ptr(), leaves.as_mut_ptr().cast());
    bn_rt_vector_nest(table, elements, std::ptr::null(), shape.as_ptr(), 3, 4);
    let mut read = [9_u32; 3];
    bn_rt_vector_dimensions(rows.as_ptr(), 2, 3, read.as_mut_ptr());
    assert_eq!(read, shape);
    bn_rt_vector_dimensions(std::ptr::null(), 0, 3, read.as_mut_ptr());
    assert_eq!(read, [0; 3]);
    bn_rt_vector_dimensions(std::ptr::null(), 4, 1, read.as_mut_ptr());
    assert_eq!(read[0], 4);
}

#[test]
fn a_store_keeps_the_rows_of_its_target() {
    let (mut from_rows, mut from) = ([EMPTY; 2], [1, 2, 3, 4, 5, 6]);
    nest(&mut from_rows, &mut from, std::ptr::null());
    let (mut to_rows, mut to) = ([EMPTY; 2], [0; 6]);
    nest(&mut to_rows, &mut to, std::ptr::null());
    // The rows of the source need not follow one another.
    from_rows.swap(0, 1);
    let kept = to_rows[1].elements;
    let dimensions = DIMENSIONS.as_ptr();
    bn_rt_vector_store(to_rows.as_ptr(), from_rows.as_ptr(), dimensions, 2, 8);
    assert_eq!(to, [4, 5, 6, 1, 2, 3]);
    assert_eq!(to_rows[1].elements, kept);
    let mut gathered = [0_i64; 6];
    let leaves = gathered.as_mut_ptr().cast();
    bn_rt_vector_gather(leaves, from_rows.as_ptr(), dimensions, 2, 8);
    assert_eq!(gathered, [4, 5, 6, 1, 2, 3]);
}

#[test]
fn a_vector_without_elements_or_a_missing_pointer_copies_nothing() {
    let dimensions = [2_u32, 0];
    let mut to = [7_i64; 1];
    let leaves = to.as_mut_ptr().cast();
    let rows = [EMPTY; 2];
    bn_rt_vector_gather(leaves, rows.as_ptr(), dimensions.as_ptr(), 2, 8);
    bn_rt_vector_gather(leaves, std::ptr::null(), DIMENSIONS.as_ptr(), 2, 8);
    bn_rt_vector_store(rows.as_ptr(), rows.as_ptr(), dimensions.as_ptr(), 2, 8);
    bn_rt_vector_store(rows.as_ptr(), rows.as_ptr(), std::ptr::null(), 2, 8);
    assert_eq!(to, [7]);
}
