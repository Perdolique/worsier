# Worsier benchmark results

Snapshot generated at 2026-12-12T18:45:18.350Z from Worsier commit `eb7479b9cf2c2aa832557de66320f2f47baef97c`.

These numbers compare end-to-end CLI time on identical inputs. They do not claim equivalent formatting features or identical output between Worsier, Prettier, and Oxfmt.

## Environment

- Machine: Mac14,6, Apple M2 Max, 12 cores, 32 GB RAM
- OS: macOS 27.0.1 (26A434), arm64
- Power: AC power, normal power mode
- Toolchain: Node 26.13.1, pnpm 12.23.0, Rust 1.100.0, Cargo 1.100.0, Hyperfine 2.0.0

## Comparative results

Each timing uses 3 warmups and 10 measured Hyperfine runs. Peak RSS is the median from the same measured runs.

Relative time normalizes each scenario to its fastest median (`1.00×`); higher values are slower.

| Scenario | Formatter | Input | Median | Relative time | Min | Max | Stddev | Throughput | Peak RSS |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Small TS stdin format | Worsier | 171 B | 32.62 ms | 1.00× | 31.75 ms | 36.73 ms | 1.38 ms | 0.00 MiB/s | 53.7 MiB |
| Small TS stdin format | Prettier | 171 B | 75.21 ms | 2.31× | 71.64 ms | 82.30 ms | 2.84 ms | 0.00 MiB/s | 76.3 MiB |
| Small TS stdin format | Oxfmt | 171 B | 44.32 ms | 1.36× | 40.35 ms | 155.96 ms | 33.40 ms | 0.00 MiB/s | 62.6 MiB |
| TypeScript parser.ts stdin format | Worsier | 516.38 KiB | 52.71 ms | 1.02× | 49.61 ms | 93.25 ms | 13.07 ms | 9.57 MiB/s | 70.0 MiB |
| TypeScript parser.ts stdin format | Prettier | 516.38 KiB | 460.79 ms | 8.94× | 432.63 ms | 502.87 ms | 19.72 ms | 1.09 MiB/s | 239.0 MiB |
| TypeScript parser.ts stdin format | Oxfmt | 516.38 KiB | 51.56 ms | 1.00× | 50.03 ms | 55.98 ms | 1.76 ms | 9.78 MiB/s | 70.8 MiB |
| Outline project write | Worsier | 9.12 MiB | 238.50 ms | 1.36× | 214.52 ms | 413.85 ms | 65.57 ms | 38.24 MiB/s | 74.5 MiB |
| Outline project write | Prettier | 9.12 MiB | 8.35 s | 47.61× | 8.20 s | 9.01 s | 289.93 ms | 1.09 MiB/s | 450.8 MiB |
| Outline project write | Oxfmt | 9.12 MiB | 175.33 ms | 1.00× | 147.58 ms | 241.01 ms | 26.99 ms | 52.02 MiB/s | 109.6 MiB |
| Outline project check on canonical output | Worsier | 9.09 MiB | 113.32 ms | 1.30× | 102.88 ms | 126.26 ms | 6.89 ms | 80.21 MiB/s | 73.8 MiB |
| Outline project check on canonical output | Prettier | 8.84 MiB | 7.85 s | 90.12× | 7.71 s | 8.25 s | 189.76 ms | 1.13 MiB/s | 417.2 MiB |
| Outline project check on canonical output | Oxfmt | 8.84 MiB | 87.15 ms | 1.00× | 83.16 ms | 96.61 ms | 3.52 ms | 101.43 MiB/s | 108.5 MiB |

## Fixtures and validation

- small: 1 file(s), 171 bytes, SHA-256 `98ef00a3eca530a6480a3aae61fb25f0a4d8a0aac8d2a0935938fe93704ea49f`
- parser: 1 file(s), 528769 bytes, SHA-256 `c882acdd1153ad25b33fe4ec7586a3a53c5de0e8d50bb80a709945a372b6a039`, revision `5be33469d551655d878876faa9e30aa3b49f8ee9`, LF line endings
- outline: 2456 file(s), 9564224 bytes, SHA-256 `ae18e7e2454676292b868c1bdcbc4e5502b149010a9f94dcdd6e1d21128769b7`, revision `cdc10b45649d04e6dcfb27fb6ca0aeadd100d2bc`

The untimed validation pass confirmed 2456 Outline source files for every tool, no lost files, successful exits, and idempotent output. Output hashes are recorded in [the JSON source](latest.json) but are intentionally not compared across formatters.

## Commands

### Small TS stdin format

- Worsier: `'<node>' '<repo>/packages/npm/bin/worsier.js' --config '<repo>/benchmark/config/worsier.jsonc' --stdin-filepath '<repo>/benchmark/fixtures/small.ts' < '<repo>/benchmark/fixtures/small.ts' > '<repo>/benchmark/.work/timed-output/small/worsier.ts'`
- Prettier: `'<node>' '<repo>/benchmark/node_modules/prettier/bin/prettier.cjs' --config '<repo>/benchmark/config/prettier.json' --ignore-path '<repo>/benchmark/config/empty-ignore' --stdin-filepath '<repo>/benchmark/fixtures/small.ts' < '<repo>/benchmark/fixtures/small.ts' > '<repo>/benchmark/.work/timed-output/small/prettier.ts'`
- Oxfmt: `'<node>' '<repo>/benchmark/node_modules/oxfmt/bin/oxfmt' --config '<repo>/benchmark/config/oxfmt.json' --ignore-path '<repo>/benchmark/config/empty-ignore' --stdin-filepath '<repo>/benchmark/fixtures/small.ts' < '<repo>/benchmark/fixtures/small.ts' > '<repo>/benchmark/.work/timed-output/small/oxfmt.ts'`

### TypeScript parser.ts stdin format

- Worsier: `'<node>' '<repo>/packages/npm/bin/worsier.js' --config '<repo>/benchmark/config/worsier.jsonc' --stdin-filepath '<repo>/benchmark/.work/fixtures/parser.ts' < '<repo>/benchmark/.work/fixtures/parser.ts' > '<repo>/benchmark/.work/timed-output/parser/worsier.ts'`
- Prettier: `'<node>' '<repo>/benchmark/node_modules/prettier/bin/prettier.cjs' --config '<repo>/benchmark/config/prettier.json' --ignore-path '<repo>/benchmark/config/empty-ignore' --stdin-filepath '<repo>/benchmark/.work/fixtures/parser.ts' < '<repo>/benchmark/.work/fixtures/parser.ts' > '<repo>/benchmark/.work/timed-output/parser/prettier.ts'`
- Oxfmt: `'<node>' '<repo>/benchmark/node_modules/oxfmt/bin/oxfmt' --config '<repo>/benchmark/config/oxfmt.json' --ignore-path '<repo>/benchmark/config/empty-ignore' --stdin-filepath '<repo>/benchmark/.work/fixtures/parser.ts' < '<repo>/benchmark/.work/fixtures/parser.ts' > '<repo>/benchmark/.work/timed-output/parser/oxfmt.ts'`

### Outline project write

- Worsier: `'<node>' '<repo>/packages/npm/bin/worsier.js' --config '<repo>/benchmark/config/worsier.jsonc' --write '<repo>/benchmark/.work/project-write/worsier'`
- Prettier: `'<node>' '<repo>/benchmark/node_modules/prettier/bin/prettier.cjs' --config '<repo>/benchmark/config/prettier.json' --ignore-path '<repo>/benchmark/config/empty-ignore' --write '<repo>/benchmark/.work/project-write/prettier'`
- Oxfmt: `'<node>' '<repo>/benchmark/node_modules/oxfmt/bin/oxfmt' --config '<repo>/benchmark/config/oxfmt.json' --ignore-path '<repo>/benchmark/config/empty-ignore' --disable-nested-config --write '<tmp>/worsier-benchmark-project-write-oxfmt'`

### Outline project check on canonical output

- Worsier: `'<node>' '<repo>/packages/npm/bin/worsier.js' --config '<repo>/benchmark/config/worsier.jsonc' --check '<repo>/benchmark/.work/validation/worsier/outline'`
- Prettier: `'<node>' '<repo>/benchmark/node_modules/prettier/bin/prettier.cjs' --config '<repo>/benchmark/config/prettier.json' --ignore-path '<repo>/benchmark/config/empty-ignore' --check '<repo>/benchmark/.work/validation/prettier/outline'`
- Oxfmt: `'<node>' '<repo>/benchmark/node_modules/oxfmt/bin/oxfmt' --config '<repo>/benchmark/config/oxfmt.json' --ignore-path '<repo>/benchmark/config/empty-ignore' --disable-nested-config --check '<tmp>/worsier-benchmark-validation-oxfmt-outline'`

## Worsier internal microbenchmarks

Criterion measures parser, rewriting, and AST verification entry points without CLI process startup. These diagnostic measurements are not comparable to the end-to-end formatter table.

| Measurement | Input | Median estimate | Throughput |
| --- | --- | ---: | ---: |
| `format_no_verify_default` | 1 MiB | 20.24 ms | 49.40 MiB/s |
| `format_no_verify_default` | 50 KiB | 0.93 ms | 52.29 MiB/s |
| `format_no_verify_default` | 512 B | 0.01 ms | 43.30 MiB/s |
| `format_no_verify_semicolons_off` | 1 MiB | 17.10 ms | 58.48 MiB/s |
| `format_no_verify_semicolons_off` | 50 KiB | 0.76 ms | 64.24 MiB/s |
| `format_no_verify_semicolons_off` | 512 B | 0.01 ms | 55.05 MiB/s |
| `format_no_verify_trailing_commas_off` | 1 MiB | 19.36 ms | 51.65 MiB/s |
| `format_no_verify_trailing_commas_off` | 50 KiB | 0.93 ms | 52.28 MiB/s |
| `format_no_verify_trailing_commas_off` | 512 B | 0.01 ms | 43.77 MiB/s |
| `parse_and_verify` | 1 MiB | 6.05 ms | 165.34 MiB/s |
| `parse_and_verify` | 50 KiB | 0.32 ms | 154.61 MiB/s |
| `parse_and_verify` | 512 B | 0.00 ms | 125.65 MiB/s |
| `single_parse` | 1 MiB | 2.81 ms | 356.18 MiB/s |
| `single_parse` | 50 KiB | 0.14 ms | 346.09 MiB/s |
| `single_parse` | 512 B | 0.00 ms | 268.80 MiB/s |

## Reproduce

See [the benchmark guide](../README.md) for prerequisites and the manual update procedure. The complete machine-readable report, including raw samples, is in [`latest.json`](latest.json).
