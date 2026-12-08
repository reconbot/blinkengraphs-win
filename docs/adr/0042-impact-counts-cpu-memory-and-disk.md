# Impact counts CPU, memory and disk equally

Top processes sorts by Impact by default. A process's Impact is the mean of three shares: its CPU, its memory, and its disk throughput, each divided by the largest value among the processes listed. Before, Impact counted only CPU and memory. That ranked a sync client writing 3.2 MB/s below an idle editor holding more memory, though the disk activity is what the user feels.

The spec defines no Impact, so this app decides it. The Impact column needs no other explanation, because the CPU, Memory and Disk columns sit beside it.

## Considered options

- **Disk as a tiebreaker only.** Rejected: a disk-bound process would still rank below any process with more CPU or memory.
- **Weights other than equal.** Rejected: no measurement supports any particular weighting, and equal weights are easier to explain.
