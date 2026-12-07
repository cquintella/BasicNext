#![no_main]

use bn_frontend::session::{SubmissionCompleteness, classify_submission};
use libfuzzer_sys::fuzz_target;

const MAX_INPUT_BYTES: usize = 4096;

fuzz_target!(|bytes: &[u8]| {
    if bytes.len() > MAX_INPUT_BYTES {
        return;
    }
    let Ok(source) = std::str::from_utf8(bytes) else {
        return;
    };
    let tokens = match classify_submission(source) {
        SubmissionCompleteness::Complete { tokens }
        | SubmissionCompleteness::Incomplete { tokens, .. }
        | SubmissionCompleteness::Invalid { tokens, .. } => tokens,
    };
    let mut offset = 0;
    for token in tokens {
        assert_eq!(token.offset, offset);
        offset += token.length;
        assert_eq!(source.get(token.offset..offset), Some(token.text.as_str()));
    }
    assert_eq!(offset, source.len());
});
