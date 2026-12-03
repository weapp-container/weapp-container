# Repository Agent Instructions

## Source file size

- Follow the repository-wide [source size and module decomposition policy](../docs/engineering/source-size-policy.md).
- Handwritten production source at 800 physical lines produces a warning. More than 1,200 lines fails the source-size check and CI.
- Split implementation and tests by cohesive behavior, contract, ownership, or lifecycle boundaries. Do not split at arbitrary line counts or use numbered part suffixes in filenames.
- Keep tests in dedicated files and divide large suites by behavior or contract. Generated code, vendored sources, and data fixtures are excluded.
- Preserve public APIs, serialized contracts, lifecycle semantics, and existing callers when moving code.
- Reduce existing oversized files incrementally, prioritizing handwritten implementation files with several thousand lines.
