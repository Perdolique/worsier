# Performance decisions

## 12 December 2026

The comparison started at `9996b1efe7336af46904d670b0036edeefe32ced` on macOS arm64. It used Rust 1.100.0, Oxc 0.160.0, Node 26.13.1 and pnpm 12.23.0. The results below compare two builds of Worsier. The [published benchmark](../benchmark/results/latest.md) compares different tools.

### Measuring the effect

Use the [benchmark fixtures and configuration](../benchmark/README.md#fixtures) with AST verification enabled. Build both revisions in release mode. For each input, alternate which build runs first. Compare output bytes, errors and a second pass before timing. Use a fresh copy for each write and check a tree already formatted by the original build. Keep copying and hashing outside the timer.

The table gives medians from 21 pairs of npm CLI processes after three warm-ups per build. It includes process startup and file operations. RSS is the peak resident memory of each process. The machine was in use, so small differences can be noise.

| Input | Time before | Time after | RSS before | RSS after |
| --- | ---: | ---: | ---: | ---: |
| TypeScript `parser.ts` | 82.1 ms | 50.8 ms | 83.0 MiB | 69.8 MiB |
| Outline write, 2,456 files | 309.1 ms | 267.7 ms | 94.9 MiB | 73.3 MiB |
| Outline clean check | 176.5 ms | 131.2 ms | 77.6 MiB | 74.1 MiB |

The [319 pairs of measurements](../benchmark/results/formatter-2026-12-12.csv) cover the npm and Rust CLIs, a separate npm startup repeat and two in-memory cases. The original build ran first in odd pairs and second in even pairs. For each runner and input, take the median of each column separately. Divide RSS bytes by 1,048,576 to get MiB. The `small-repeat` series used five warm-ups and 101 pairs. Its medians were 36.80 and 36.83 ms, with no clear gain.

For the in-memory comparison, load the same files in path order, resolve the config once and time a single worker calling `format_text` and dropping each result. Over 25 pairs after two warm-ups, `parser.ts` fell from 45.8 to 16.8 ms and Outline from 373.3 to 187.0 ms. A separate build counted live bytes requested from the Rust allocator. Peak requests fell by 68% and 63% respectively. The allocator can reserve pages that never contribute to RSS.

### Limits and output checks

A wider run covered 322 input and configuration pairs, including synthetic stress cases. Eight showed higher median peak RSS. In a repeat with 31 pairs per case, four still used 0.21% to 6.60% more memory. These included semicolon insertion on a long list of declarations.

Across 1,333,572 input and configuration comparisons, 1,179,967 gave the same result, including unchanged errors. The other cases covered errors in the original build (66,424), unstable second passes (49,336), layout growth caught by diagnostic limits (26,670), unchecked output that failed AST verification (6,679) and fixes to keep directives next to their targets (4,496). No changed case produced a new error or changed again on the second pass. These counts include generated cases and repeated configurations.

### What to keep and when to retest

| Decision | Evidence and trade-off | Retest when |
| --- | --- | --- |
| Keep the original AST and reuse exact parses | On Outline, Oxc calls fell from 10,082 to 5,012 with all 2,455 output checks intact. Quote edits can move spans. The formatter reparses if an escape change could affect a directive. | An Oxc upgrade changes the [token mutation feature](https://github.com/oxc-project/oxc/blob/87e38f3270b00341695e02e8aaf681e9e985e4a3/crates/oxc_parser/Cargo.toml#L52-L55), or a new rule reads raw literal spellings. Compare spans, comments, tokens and ASTs against fresh parses. |
| Keep shared line positions and bounded indentation scans | On 2,048 imports sharing a line, stopping two reverse scans at the relevant syntax reduced their successive formatting medians from 15.6 to 7.7 ms and from 7.5 to 3.1 ms. | A new layout rule changes indentation or the meaning of a line break. Include long single lines, bare CR and CRLF. |
| Reuse an expansion of identical union text | This removed repeated layout work and reduced paired time on `parser.ts` by 21% in the isolated comparison. Space after a removed terminator can still require another layout pass. | Union width, parent alignment or guard placement changes. Check long nested types, comments and directive targets. |
| Keep two batches for initial file checks from 128 paths with a shared explicit config, no ignores and default worker settings | With identical formatter code, the clean Outline check took 14% less elapsed time and 8% more CPU time on macOS. The Linux container check was inconclusive. | The filesystem, number of workers or config discovery rules change. Test both sides of 128, duplicate file identities and the first reported error. |
| Reject an extra [standalone lexer](https://github.com/oxc-project/oxc/pull/24172) pass | With reusable scratch space, the AST plus lexer used 14% less RSS on Outline but took 31% more time than the parser with tokens. The lexer alone missed syntax errors. | The parser can consume those tokens directly and still report the same errors and ranges. |
| Reject a smaller fixed token reservation in a private Oxc build | Reserving one token per four bytes reduced Outline RSS by 20% but increased it by 10% on import-heavy input and 8% on dense punctuation. | Oxc exposes a supported way to size or release tokens separately from the tree. |
| Keep the module name index as an upstream experiment | Indexing 8,192 import and export pairs reduced time from 213.5 to 29.3 ms. Only 11 Outline files used the index, with no clear overall gain. | Oxc changes its [lookup](https://github.com/oxc-project/oxc/blob/87e38f3270b00341695e02e8aaf681e9e985e4a3/crates/oxc_parser/src/module_record.rs#L162-L177), or large re-export lists become common. Compare records and diagnostics. |
| Keep the npm launcher | On the 171-byte stdin fixture a 101-pair repeat showed no reliable startup gain. Three alternate loaders changed missing-file or Node flag behaviour. | Node changes module loading or the package changes its entry point. Check error output and exit status as well as time. |
