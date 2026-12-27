/**
 * What `cargo run --release -p xtask -- e2e --students 30 --release` measured.
 * TEST_REPORT.md has the complete result.
 */
export const measured = {
  date: "28 December 2026",
  machine: "Windows 11 laptop with 8 processor threads, running on its battery",
  /** Milliseconds until it was done at all 30 student PCs. */
  connect: 300,
  pictures: 73,
  lock: 2.5,
  question: 1.9,
  /** Percent of the whole processor, and megabytes. */
  processor: 0.2,
  memory: 21,
  student: { processor: 0.08, memory: 8 },
};

export const release = { version: "0.1.0", size: "28 MB" };
