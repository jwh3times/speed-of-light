// Disposable #224. Drive the same in-memory owner with delayed replies and a scripted observer.
using System;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;

static partial class Trial
{
    static async Task ReconcileTimeouts()
    {
        static TaskCompletionSource<T> Signal<T>() => new(TaskCreationOptions.RunContinuationsAsynchronously);
        int rounds = 0, active = 0, idle = 0, blocked = 0;
        async Task Round(bool opening, string scenario)
        {
            var original = Guid.NewGuid();
            var candidate = Guid.Empty;
            var closed = Guid.Empty;
            var close = Signal<CloseEvidence>();
            var start = Signal<bool>();
            var read = Signal<Observation>();
            var check = Guid.Empty;
            int closes = 0, starts = 0, reads = 0;
            using var timeout = new CancellationTokenSource();
            var owner = new CaptureOwner(original, id => {
                closed = id;
                return Interlocked.Increment(ref closes) == 1 ? close.Task : Task.FromResult(CloseEvidence.Absent);
            }, id => {
                candidate = id;
                return Interlocked.Increment(ref starts) == 1 && opening ? start.Task : Task.FromResult(true);
            }, nonce => {
                check = nonce;
                Interlocked.Increment(ref reads);
                return read.Task;
            });
            if (opening) close.SetResult(CloseEvidence.Absent);
            var retired = owner.Snapshot().Active.GetValueOrDefault();
            Require(retired != Guid.Empty && owner.Request(original,false) == null,"Capture ID accepted as permission");
            var operation = owner.Request(retired,true,timeout.Token)!;
            Require(owner.Snapshot().Phase == (opening ? CapturePhase.Opening : CapturePhase.Closing),
                "Did not reach intended wait");
            var expected = opening ? candidate : original;
            timeout.Cancel();
            Require(await operation == CapturePhase.Blocked && owner.Reconcile() == null && reads == 0 &&
                owner.Request(retired,true) == null && owner.IdleTicket() == null,"Early recovery");
            // A late result ends the operation. It never initiates a retry or proves current state.
            if (opening) start.SetResult(scenario != "contradiction");
            else close.SetResult(scenario is "absent" or "contradiction" ? CloseEvidence.Absent : CloseEvidence.Unknown);
            Require(owner.Snapshot().Phase == CapturePhase.Blocked && owner.Request(retired,false) == null,
                "Completion alone reopened capture");

            if (scenario == "expired probe")
            {
                using var expired = new CancellationTokenSource();
                var stale = owner.Reconcile(expired.Token)!;
                var oldCheck = check;
                expired.Cancel();
                Require(await stale == CapturePhase.Blocked,"Expired observation accepted");
                var late = read;
                read = Signal<Observation>();
                var retry = owner.Reconcile()!;
                Require(check != oldCheck,"Reused observation ID");
                late.SetResult(new(oldCheck,Presence.Absent));
                Require(owner.Snapshot().Phase == CapturePhase.Checking && !retry.IsCompleted,
                    "Late reply completed a newer probe");
                read.SetResult(new(check,Presence.Occupied,Guid.NewGuid()));
                Require(await retry == CapturePhase.Blocked && reads == 2,"Overlapping observations");
                read = Signal<Observation>();
            }

            int before = reads;
            var probes = new Task<CapturePhase>?[64];
            Parallel.For(0,probes.Length,i => probes[i] = owner.Reconcile());
            Require(probes.Count(p=>p != null) == 1 && reads == before + 1 &&
                owner.Snapshot().Phase == CapturePhase.Checking && owner.Request(retired,true) == null &&
                owner.Start(retired) == null,"Concurrent probe or mutation");
            var probe = probes.Single(p=>p != null)!;
            var observation = scenario switch {
                "absent" or "expired probe" => new Observation(check,Presence.Absent),
                "owned" or "contradiction" => new Observation(check,Presence.Owned,expected,true),
                "ID only" => new Observation(check,Presence.Owned,expected),
                "wrong capture" => new Observation(check,Presence.Owned,Guid.NewGuid(),true),
                "foreign" => new Observation(check,Presence.Occupied,Guid.NewGuid()),
                "old reply" => new Observation(Guid.NewGuid(),Presence.Absent),
                "mixed evidence" => new Observation(check,Presence.Absent,expected,true),
                _ => new Observation(check,Presence.Unknown)
            };
            if (scenario == "read failure") read.SetException(new InvalidOperationException());
            else read.SetResult(observation);
            var state = await probe;
            Require(owner.Snapshot().Phase == state && closes == 1 && starts == (opening ? 1 : 0) &&
                owner.Request(retired,true) == null && owner.Request(expected,false) == null,
                "Unrequested effect or stale ticket accepted");
            Console.WriteLine($"{(opening ? "start" : "cleanup")} timeout | {scenario} | {state} | reads={reads}");
            if (scenario is "absent" or "expired probe")
            {
                var ticket = owner.IdleTicket();
                Require(state == CapturePhase.Idle && ticket.HasValue && owner.Start(retired) == null,
                    "Absence did not retire old requests");
                var launched = owner.Start(ticket.GetValueOrDefault());
                Require(launched != null && await launched == CapturePhase.Active &&
                    owner.Start(ticket.GetValueOrDefault()) == null && starts == (opening ? 2 : 1),
                    "Explicit start did not run exactly once");
                idle++;
            }
            else if (scenario == "owned")
            {
                var ticket = owner.Snapshot().Active;
                Require(state == CapturePhase.Active && ticket.HasValue && ticket != expected,"Missing fresh ticket");
                var cleanup = owner.Request(ticket.GetValueOrDefault(),false);
                Require(cleanup != null && await cleanup == CapturePhase.Idle && closed == expected && closes == 2 &&
                    owner.Request(ticket.GetValueOrDefault(),true) == null,"Reconciled wrong capture");
                active++;
            }
            else
            {
                Require(state == CapturePhase.Blocked && owner.IdleTicket() == null &&
                    owner.Snapshot().Active == null && owner.Start(retired) == null,"Ambiguity accepted");
                blocked++;
            }
            rounds++;
        }

        foreach (bool opening in new[]{false,true})
            foreach (string scenario in new[]{"absent","owned","foreign","unknown","ID only","wrong capture",
                "contradiction","old reply","mixed evidence","read failure","expired probe"})
                await Round(opening,scenario);
        Console.WriteLine($"Scenarios={rounds} idle={idle} active={active} blocked={blocked} concurrent probe requests={rounds*64}");
    }
}
