// Throwaway #224. One in-memory owner for requests from our own callers.
// No process, trace, pipe or device access. The only effects are supplied by the simulation.
using System;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;

static partial class Trial
{
    enum CapturePhase { Active, Closing, Opening, Idle, Blocked }
    enum CloseEvidence { Absent, Occupied, Unknown }

    sealed class CaptureOwner(Guid initial, Func<Guid,Task<CloseEvidence>> close,
        Func<Guid,Task<bool>> startExclusive, CancellationToken deadline)
    {
        readonly object gate = new();
        Guid session = initial;
        CapturePhase phase = CapturePhase.Active;
        bool restartWanted;
        TaskCompletionSource<CapturePhase>? pending;

        public (CapturePhase Phase, Guid? Active) Snapshot()
        {
            lock (gate) return (phase, phase == CapturePhase.Active ? session : null);
        }

        // A null result means that this request no longer owns the current lifetime.
        public Task<CapturePhase>? Request(Guid expected, bool restart)
        {
            TaskCompletionSource<CapturePhase> result;
            lock (gate)
            {
                if (expected == Guid.Empty || expected != session) return null;
                if (phase == CapturePhase.Closing)
                {
                    restartWanted |= restart;
                    return pending!.Task;
                }
                if (phase != CapturePhase.Active) return null;
                phase = CapturePhase.Closing;
                restartWanted = restart;
                pending = result = new(TaskCreationOptions.RunContinuationsAsynchronously);
            }
            // Only the caller that retired the active session can perform its cleanup.
            _ = Drive(expected,result);
            return result.Task;
        }

        async Task Drive(Guid old, TaskCompletionSource<CapturePhase> result)
        {
            void Finish(CapturePhase next)
            {
                // Called under gate. A failed or ambiguous operation stays blocked.
                phase = next;
                pending = null;
                restartWanted = false;
                result.SetResult(next);
            }
            try
            {
                var evidence = await close(old).WaitAsync(deadline);
                lock (gate)
                {
                    if (evidence != CloseEvidence.Absent) { Finish(CapturePhase.Blocked); return; }
                    if (!restartWanted) { Finish(CapturePhase.Idle); return; }
                    phase = CapturePhase.Opening;
                }
                var next = Guid.NewGuid();
                bool opened = await startExclusive(next).WaitAsync(deadline);
                lock (gate)
                {
                    if (opened) session = next;
                    Finish(opened ? CapturePhase.Active : CapturePhase.Blocked);
                }
            }
            catch (Exception e)
            {
                Console.WriteLine($"Simulated operation failed ({e.GetType().Name})");
                lock (gate) Finish(CapturePhase.Blocked);
            }
        }
    }

    static async Task Coordinate()
    {
        static TaskCompletionSource<T> Signal<T>() => new(TaskCreationOptions.RunContinuationsAsynchronously);
        const int callers = 64;
        int totalCloses = 0, totalStarts = 0, totalFresh = 0;
        async Task Round(string scenario, bool verbose)
        {
            var first = Guid.NewGuid();
            using var deadline = new CancellationTokenSource();
            var closing = Signal<CloseEvidence>();
            var opening = Signal<Guid>();
            var opened = Signal<bool>();
            int closes = 0, starts = 0;
            Guid closed = Guid.Empty;
            var owner = new CaptureOwner(first, id => {
                Interlocked.Increment(ref closes);
                closed = id;
                return closing.Task;
            }, id => {
                Interlocked.Increment(ref starts);
                opening.TrySetResult(id);
                return opened.Task;
            },deadline.Token);
            var calls = new Task<CapturePhase>?[callers];
            // Hold completion until every caller has submitted, including the last restart.
            bool onlyClose = scenario == "close only";
            bool late = scenario == "late restart";
            Parallel.For(0,late ? callers-1 : callers,i =>
                calls[i] = owner.Request(first,!onlyClose && !late && i%2 == 1));
            if (late) calls[^1] = owner.Request(first,true);
            Require(closes == 1 && closed == first && starts == 0 &&
                calls[0] != null && calls.All(t=>t == calls[0] && !t!.IsCompleted) &&
                owner.Snapshot() == (CapturePhase.Closing,(Guid?)null) &&
                owner.Request(Guid.NewGuid(),true) == null,"Duplicate cleanup or premature restart");
            var completion = calls[0]!;
            if (verbose) Console.WriteLine($"{scenario} | {callers} callers sharing one pending cleanup, starts={starts}");

            if (scenario == "cleanup timeout") deadline.Cancel();
            else closing.SetResult(scenario switch {
                "still occupied" => CloseEvidence.Occupied,
                "unknown" => CloseEvidence.Unknown,
                _ => CloseEvidence.Absent
            });
            bool willStart = scenario is "overlap" or "late restart" or "name taken" or "start failure" or "start timeout";
            bool succeeds = scenario is "overlap" or "late restart";
            Guid? next = null;
            if (willStart)
            {
                var id = await opening.Task.WaitAsync(TimeSpan.FromSeconds(3));
                Require(id != first && id != Guid.Empty && starts == 1 && closes == 1 &&
                    owner.Snapshot() == (CapturePhase.Opening,(Guid?)null) &&
                    owner.Request(first,true) == null && owner.Request(id,false) == null &&
                    !completion.IsCompleted,"Requests crossed into opening");
                if (scenario == "start timeout") deadline.Cancel();
                else if (scenario == "start failure") opened.SetException(new InvalidOperationException());
                else opened.SetResult(succeeds);
                if (succeeds) next = id;
            }
            var expected = succeeds ? CapturePhase.Active : onlyClose ? CapturePhase.Idle : CapturePhase.Blocked;
            var outcome = await completion.WaitAsync(TimeSpan.FromSeconds(3));
            if (deadline.IsCancellationRequested)
            {
                // Expiring a wait never implies the underlying operation was undone.
                if (scenario == "cleanup timeout") closing.SetResult(CloseEvidence.Absent);
                else opened.SetResult(true);
                Require(await completion == CapturePhase.Blocked,"Late response changed the result");
                Console.WriteLine("  delivered late success after deadline");
            }
            Require(outcome == expected && owner.Snapshot() == (expected,next) &&
                owner.Request(first,false) == null && owner.Request(first,true) == null &&
                closes == 1 && starts == (willStart ? 1 : 0),"Unexpected terminal state or repeated effect");
            if (verbose) Console.WriteLine($"  outcome={outcome} cleanup={closes} start attempts={starts} old requests refused");
            totalCloses += closes;
            totalStarts += starts;
            if (next is Guid second)
            {
                // Reuse the owner. The already-completed close simulates an immediate response.
                var fresh = owner.Request(second,false);
                Require(fresh != null && await fresh == CapturePhase.Idle && closes == 2 && closed == second &&
                    owner.Request(second,false) == null && starts == 1,"Fresh cleanup did not retire exactly once");
                totalFresh += closes - 1;
                if (verbose) Console.WriteLine("  fresh capture closed once, duplicate refused");
            }
        }

        foreach (string scenario in new[]{"close only","late restart","overlap","still occupied",
            "unknown","cleanup timeout","name taken","start failure","start timeout"})
            await Round(scenario,true);
        totalCloses = totalStarts = totalFresh = 0;
        const int rounds = 1000;
        for (int i = 0; i < rounds; ++i) await Round("overlap",false);
        Console.WriteLine($"Mixed rounds={rounds} requests={rounds*callers} original closes={totalCloses} " +
            $"exclusive starts={totalStarts} fresh closes={totalFresh}");
        Console.WriteLine("All in-memory scenarios completed");
    }
}
