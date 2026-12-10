//! Regression test for the NUL-byte embed failure: a text with an interior `\0` byte must embed.
//!
//! The tokenizer input must be a byte slice, not a `CString`: a `CString` rejects an interior NUL
//! with "nul byte found in provided data", and the document is then reported as "could not be
//! embedded". `LlamaVocab::tokenize` takes a byte slice, so the byte is passed through.
//!
//! `#[ignore]` because it needs the embedding model in the hf-hub cache (CI has none). Run by hand:
//!
//! ```text
//! cargo test -p rqmd-llm --test embed_nul -- --ignored --nocapture
//! ```

use rqmd_llm::{EMBED_DIM, InferenceBackend, LlamaCppBackend, LlamaCppConfig};

#[test]
#[ignore = "needs the embedding model in the hf-hub cache"]
fn text_with_an_interior_nul_byte_embeds() {
    let mut backend = LlamaCppBackend::new(LlamaCppConfig::default()).expect("backend");
    let with_nul = "before\0after, and a second line\nwith more text";
    let vectors = backend
        .embed_batch_passage(&[with_nul, "plain text without the byte"])
        .expect("a text with an interior NUL byte must embed");
    assert_eq!(vectors.len(), 2);
    for v in &vectors {
        assert_eq!(v.len(), EMBED_DIM);
        assert!(v.iter().all(|x| x.is_finite()), "non-finite component");
        assert!(v.iter().any(|x| *x != 0.0), "all-zero vector");
    }
}
