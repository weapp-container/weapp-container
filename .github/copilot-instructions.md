# Repository Agent Instructions

## Source file size

- Keep handwritten implementation files near or below 1,000 lines. Treat 1,500 lines as a review threshold and split files that exceed it along cohesive domain, ownership, or lifecycle boundaries.
- When extending an existing file above 1,000 lines, assess whether the change belongs in a focused module instead of increasing the oversized file.
- Apply the same cohesion guidance to tests. Split large test suites by behavior or contract. Generated code, vendored sources, and data fixtures are excluded from these thresholds.
- Prefer meaningful modules that keep related behavior together. Avoid splitting solely to satisfy a line count, and preserve public APIs, lifecycle semantics, and existing callers when moving code.
- Reduce existing oversized files incrementally, prioritizing handwritten implementation files with several thousand lines.
