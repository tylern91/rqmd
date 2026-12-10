# Section-only embedding, Stage 1 measurement (2026-12-10)

Closes the measurement asked for in [#294](https://github.com/tylern91/rqmd/issues/294). The design note ([section-embed-rules.md](../design/section-embed-rules.md)) defines Stage 1 as a read-only count of the chunks a per-collection "embed only these sections" rule would keep, and sets the bar for building the feature. This note reports that count on three real collections.

## Method

- **Test:** `crates/rqmd-core/tests/section_embed_measurement.rs`, an `#[ignore]` test in the style of `chunk_merge_measurement.rs`. For every distinct active document of one collection it runs `chunk_document_for_path`, finds the Markdown sections whose heading starts (case-insensitively) with `summary`, `tl;dr`, `overview` or `key points`, and counts the chunks whose byte range overlaps one of them. A section runs from its heading to the next heading of the same or a higher level; headings inside fenced code blocks do not count.
- **Index:** an APFS clone (`cp -c`) of the index in use, opened read-only. `update` and `embed` were not run on the clone.
- **Corpus:** every active document of each collection, not a sample: agent memory notes (the collection the maintainer chose for this measurement), platform and runbook docs, and product specs. No file names or text from them appear here.
- **Command:** `RQMD_MEASURE_INDEX=<clone>/index.sqlite RQMD_MEASURE_COLLECTION=<collection> cargo test -p rqmd-core --test section_embed_measurement -- --ignored --nocapture`.
- **Cross-check:** a raw SQL count of documents with a heading line starting `# ` to `#### ` followed by one of the four patterns agrees with the test for the memory notes (0 documents).

## Results

| Collection | Documents | Chunks | Chunks kept | Chunks saved | Documents with no matching heading | Documents shared with another collection |
|---|---|---|---|---|---|---|
| Agent memory notes | 1,309 | 2,156 | 0 | 2,156 (100.0%) | 1,309 (100.0%) | 1 (0.1%) |
| Platform and runbook docs | 1,944 | 6,387 | 384 | 6,003 (94.0%) | 1,664 (85.6%) | 12 (0.6%) |
| Product specs | 1,697 | 6,627 | 28 | 6,599 (99.6%) | 1,678 (98.9%) | 0 (0.0%) |

Restricted to documents that split into more than one chunk (the only ones a section rule can thin out), the picture is the same: 277 memory notes keep 0 of 1,124 chunks, 908 platform docs keep 352 of 5,351 and 1,214 product specs keep 27 of 6,144, and 100.0%, 72.7% and 98.5% of those documents have no matching heading.

## What the numbers support

- **The saving is not a saving.** The design's bar asks for at least 40% of chunks saved. Every collection clears it on paper (94% to 100%), but almost all of it is whole documents: 85.6% to 100% of documents have no heading the candidate patterns match, and under the design's rule such a document gets no vectors at all. That removes the document from vector search; it does not trim redundant chunks.
- **The patterns do not describe these notes.** Agent memory notes use no summary-style headings (0 of 1,309 documents). The other two collections have a few (about 14% of platform docs, 1% of product specs), which is where the 384 and 28 kept chunks come from.
- **Stage 2 was not run.** The design runs retrieval measurement only if Stage 1 passes. Stage 1 clears its number only by dropping documents, so building a prototype to confirm that retrieval gets worse would measure the obvious.
- **The existing per-document rules cover the real need.** The design's own comparison point, `--embed-max-bytes` or `--embed-ignore`, thins or excludes whole documents deliberately and predictably.

## Decision

**Do not build** the per-collection section rule with this pattern family. This overrides the design note's bar as written: the 40% saving condition is met on all three collections, and the retrieval half was not measured. The override rests on the no-matching-heading figures, because a saving made of dropped documents is not the trade the bar was written to approve. The design note's "Bar" paragraph should gain the second condition below if the rule is ever reconsidered. Close #294 with these numbers, as its third acceptance criterion provides. Reopen if a collection shows both at least 40% of chunks saved and fewer than 10% of documents without a matching heading (a proposed condition: the second figure is what separates trimming from dropping documents), measured by re-running the test above.

## Limits

- One pattern list and heading-prefix matching on ATX headings (`#` to `######`); Setext headings and bold pseudo-headings are not seen. A corpus that marks its summaries differently would need its own list.
- One index clone on 2026-12-10; the collections change daily.
- Chunk and heading counts only. No retrieval metric was measured, so this note makes no claim about how much search quality a section rule would cost beyond the dropped documents.
