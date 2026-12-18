### Added

- Tests can replay a GPU's recorded operations, writes included, through `sol-core`'s
  `recording::replay` without a vendor driver or a model of the GPU, so a driver that accepted a
  write and ignored it still reads back its old value. Each GPU must make its calls in the recorded
  order with the exact values written, while different GPUs may be polled in any order. An
  unexpected call fails the test with the GPU, the operation's index and both calls, and so does a
  recorded call nothing made, such as a skipped restore. A test can focus on one interval of a
  recording, and can add a clearly marked synthetic response for a call the recording never saw;
  no response is ever made up. Replay keeps virtual time from the recorded start and duration of
  each call, so a slow driver call stands apart from the gap between polls without the test
  sleeping.
