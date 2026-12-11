# Query-expansion token budget on a second judged set (2026-12-11)

Closes [#333](https://github.com/tylern91/rqmd/issues/333). The [2026-12-10 note](2026-12-10-retrieval-variants-on-notes.md) found that a 64-token expansion budget (M2) scored a little better than the default 256 on 49 judged queries over notes, but a sign test could not separate the gain from chance (p about 0.29). #333 asked for a second judged set before any setting ships.

**Decision: do not ship.** On the second set, budget 64 makes 6 queries better and 6 worse and lowers nDCG@10 and MRR@10. Budget 128 returns the same ranking as 256 for every query. Neither passes the bar in #333 (at least 8 better and at most 1 worse of 49, no aggregate metric lower, mean latency under +10%). `RQMD_EXPAND_MAX_TOKENS` stays research-only, in [2026-12-10-retrieval-variants.patch](2026-12-10-retrieval-variants.patch).

## Judged set

- **Corpus:** the same three Markdown collections of the index in use as the 2026-12-10 note, cloned with `cp -c` into a scratch directory. Every run was read-only (`rqmd eval --judgements`); `update` and `embed` were never run on the clone.
- **Sample:** 50 notes drawn with a new fixed seed (7; the first set used 42), 20 from the first collection and 15 from each of the others, files of 611 to 39,904 bytes, index files left out, the same rules as the first set.
- **Judgements:** document first, query second, as before: one query per note that a person who half-remembers it would type (9 to 20 words). One note was skipped, leaving **49 queries with one relevant document each**.
- **Privacy:** the sample and judgement files live outside the repository. This note carries no query text and no file names.

## Method

The binary is built from 6e44e9d with [2026-12-10-retrieval-variants.patch](2026-12-10-retrieval-variants.patch) applied, where `RQMD_EXPAND_MAX_TOKENS` replaces the 256-token constant in `LlamaBackend::generate` and an unset variable keeps 256. Each configuration ran twice, interleaved (base, 64, 128, then again), on the same clone:

```
RTK_DISABLED=1 RQMD_QUERY_CACHE=0 RQMD_INDEX_DIR=<index clone> [RQMD_EXPAND_MAX_TOKENS=<n>] \
  rqmd eval --judgements <judgements.jsonl> --mode hybrid --json
```

Hybrid mode, k=10, expansion and reranking on. A query counts as better or worse only when its mean nDCG@10 over the two runs moves by more than 0.01 and more than its own run-to-run spread.

## Results

| Budget | nDCG@10 | MRR@10 | Hit@10 | Mean latency | p95 latency | Queries better / worse / same |
|---|---|---|---|---|---|---|
| 256 (default) | 0.4760 | 0.3844 | 0.7755 | 21.6 s | 28.0 s | — |
| 64 | 0.4670 (-0.0090) | 0.3666 (-0.0178) | 0.7959 (+0.0204) | 19.3 s (-10.8%) | 24.5 s | 6 / 6 / 37 |
| 128 | 0.4760 (+0.0000) | 0.3844 (+0.0000) | 0.7755 (+0.0000) | 20.6 s (-4.9%) | 26.6 s | 0 / 0 / 49 |

Values are means of the two runs. The two runs of each configuration gave identical metrics and identical per-query nDCG@10 on all 49 queries, so as on the first set the quality metrics have no run-to-run noise.

- **64:** finds one more relevant document in the top 10 (Hit@10 +0.0204) but ranks the found ones lower: 6 queries improve and 6 get worse, a two-sided sign test gives p = 1.0, and nDCG@10 and MRR@10 both drop. On the first set the same budget gave +0.0194 nDCG@10 with 6 better and 2 worse; the gain does not replicate.
- **128:** every query returns the same ranking as at 256. Generation stops early once the `hyde:` line is complete, so on this set no expansion reached 128 tokens and the cap never applied.
- **Latency:** 128 was 4.9% faster than the default while producing the same output, so differences of about 5% in mean latency are noise on this machine. The 64 budget's 10.8% saving is about twice that and is likely real: shorter expansions are cheaper to generate and to search.

## Decision against the #333 bar

| Criterion | 64 | 128 |
|---|---|---|
| At least 8 better, at most 1 worse | 6 better, 6 worse: fails | 0 / 0: fails |
| No aggregate metric lower | nDCG@10 and MRR@10 lower: fails | equal: passes |
| Mean latency under +10% | -10.8%: passes | -4.9%: passes |

Neither budget is shipped as a setting, and the default stays 256. A shorter budget trades ranking quality for about 10% of query time, and two judged sets disagree on the direction of the quality change. Revisit only with a larger judged set (a few hundred queries), where a gain of this size could be told apart from chance.

## Reproducing

Check out 6e44e9d in a worktree, `git apply` the patch, build with `cargo build --release -p rqmd-cli --locked`, clone an index with `cp -c`, write a judgement file in the JSONL format `rqmd eval` reads, and run the command above for each budget.
