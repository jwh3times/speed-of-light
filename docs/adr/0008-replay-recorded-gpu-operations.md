# Replay recorded GPU operations in order on each device

For #20, regression tests replay the results a driver returned, including errors and writes
that succeeded but had no effect. A state model could make a faulty driver look correct by
returning the value just written. The simulator remains the place to model hypothetical behaviour.

Wrap the backend and each GPU in `sol-core` so each recorded call reaches the underlying
implementation exactly once. Observe initialisation failures separately because they occur
before a backend exists. This keeps recording out of vendor code and lets tests exercise
discovery, tuning and service behaviour without loading a driver.

The read-only recorder owns rediscovery after device loss. It retries after 2, 4, 8, 16 and
then 30 seconds, continuing at 30 seconds while healthy GPUs keep sampling. This lets tests
observe a device returning without changing the running service's recovery policy (#32).
Only an explicitly authorised selftest can contribute real writes in the first version.
The recorder adds no writes and replay stays in tests.

Replay matches each GPU's operations in order, including exact write arguments. Independent GPUs
can be polled in a different order. An unexpected call fails the test with the device, operation
index, expected call and actual call. Unused operations also fail the test, since a skipped
restore could otherwise go unnoticed. A focused test can explicitly select a smaller sequence
and must consume all of it. It can also leave out a device read it never makes, such as the
tuning state the recorder reads each sample, but never a write or discovery. Each regression
test also asserts the behaviour it protects.

Record each operation's start relative to a monotonic origin and its duration. Tests use virtual
time so they can distinguish a slow driver call from a gap between polls without sleeping.

## Consequences

A fix can introduce a call the original recording cannot answer. For example, a fan's current
speed cannot tell us the target the driver would have reported while the fan was spinning up.
Keep the recording intact and mark any responses added by the test as synthetic. Those responses
can exercise a fix but cannot serve as evidence for the compatibility matrix.
