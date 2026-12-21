# Give recordings their own format and privacy rules

A hardware report is a snapshot. A recording links many observations across time and can
expose identifiers in driver errors. For #20, keep the existing report unchanged and give
recordings an independent schema. Each segment is one pretty-printed JSON document so contributors
can inspect it before sharing and reviewers can see changes to regression fixtures in Git.

## Long recordings

An intermittent fault may take days to appear. A read-only capture defaults to 60 seconds,
accepts longer durations without a fixed ceiling and can run continuously until stopped.
Limit each segment to 32 MiB and rotate to numbered files for both timed and continuous
captures. A common recording identifier, sequence numbers and one elapsed timeline let
[replay](0008-replay-recorded-gpu-operations.md) follow operations across segment boundaries.

Each segment carries enough context to replay it independently. Mark inherited device metadata
so replay never counts it as a fresh observation. Include a SHA-256 checksum of the contents
and link to the preceding segment's checksum. Check continuity when replaying a sequence and
reject unexplained gaps. A contributor can recompute the checksums, so they detect accidental
damage and mixed files but cannot prove who produced the observations.

Keep every segment by default. If storage runs short, stop capture and preserve completed
segments. Only an explicit rolling storage limit permits discarding this recording's oldest
completed segments. Never overwrite a pre-existing destination.

Persist redacted observations incrementally and flush at least every five seconds while data
arrives. Publish finished JSON atomically. Distinguish a graceful interruption from a capture
failure. Explicit recovery copies only complete, validated observations into a new file marked
incomplete and leaves the partial file intact. A recording error or a cancellation request
must never preempt a selftest's attempt to restore the GPU.

## Selftest recordings

Added for #154: a recording of an authorised selftest (`sol selftest --write --record`) is its
own kind of schema-1 file, one sealed document per selftest, marked `"kind": "selftest"`, and the
timed reader refuses it. It is the exception to incremental persistence: the recorder holds the
redacted calls in memory and the file is written once, when the selftest ends, finished,
cancelled or aborted by a failed first read. The reason is its size: a selftest makes about 22
calls over about 15 seconds on hardware, and the recorder keeps at most 1,000. The accepted cost
is that a crash of `sol` loses the recording and can leave an empty temporary file beside the
destination. The destination is still checked new and reserved before the first change,
published without replacing anything, and kept under its temporary name if the name was taken
meanwhile.

## Privacy

Recordings stay local until the user shares them. Give each GPU a pseudonym stable only within
the recording, including after rediscovery. Omit PCI bus addresses, usernames, hostnames,
paths and absolute timestamps.
Keep the GPU model, architecture, driver and VBIOS versions, readings and tuning values.
Keep error categories and only explicitly allowed structured details. Arbitrary driver messages
can contain identifiers, so omit raw text before writing anything, including recovery files.

## Format ownership

Archived fixtures need to survive changes to Rust domain types. Keep versioned recording types
and explicit conversions in `sol-core` alongside validation, redaction and replay. This costs
extra mapping code but lets core and service tests use the same evidence without depending on
the CLI. The CLI owns sampling, naming and publishing segment files, recovery, inspection and
extraction. `sol-core` decides where a segment ends, so the size limit holds for every writer.

## Validation and maintenance

Start with `recording_schema: 1`. Treat recordings as untrusted input. Check size, structure,
device references and timing before replay. Reject unknown fields and unsupported versions
with actionable errors. Unusual readings may be the reason for the report, so preserve them
when the device types can represent them. Provide an
explicit migration tool when a schema change requires conversion.

Schema 1 is still being completed until #20 closes. Until then, a release may add to it, and
files from an earlier build are refused with a message to record them again rather than
migrated. Checksums (v0.17), segments (v0.18) and discovery run again after a GPU is lost
(v0.19) were added this way. No committed fixture uses
an earlier form, and none is worth converting. The regression fixtures committed meanwhile are
simulated and rebuilt by their generator when schema 1 changes. Once #20 closes, a change that
breaks an existing file bumps the schema and comes with its migration tool.

Keep small, reviewed, redacted fixtures alongside their tests. Identify the source issue,
schema, relevant hardware and behaviour each test protects. Keep large diagnostic captures
out of Git. A recording can support a hardware report or selftest result. A passing replay
cannot establish that a driver deserves a verified entry in the compatibility matrix.
