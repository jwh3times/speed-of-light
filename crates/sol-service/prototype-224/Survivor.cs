// Disposable #224. Real caller lifetimes, simulated capture. Only the surviving helper
// may touch the in-memory capture. The caller can lose a reply or replay an old ticket.
using System;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;

static partial class Trial
{
    // This child has no capture backend. The parent closes stdin on all exit paths.
    static int SimulatedCaller()
    {
        var requests = Console.ReadLine();
        if (requests == null) return 1;
        Console.WriteLine(requests);
        if (Console.ReadLine() != "pause") return 0;
        Console.WriteLine("waiting");
        if (Console.ReadLine() == "resume") Console.WriteLine(requests);
        return 0;
    }

    sealed class SurvivorCase
    {
        // Reference identity is meaningful ONLY inside this simulated store.
        sealed record Capture(Guid Id);
        readonly bool opening;
        readonly string scenario;
        readonly CaptureOwner owner;
        readonly TaskCompletionSource<bool> finished = new(TaskCreationOptions.RunContinuationsAsynchronously);
        Capture? live, receipt;
        Guid candidate;
        readonly Guid original;
        Task? effect;
        int starts, closes, reads;
        Task<CapturePhase>? reply;
        public Guid Ticket { get; }

        public SurvivorCase(bool opening, string scenario)
        {
            this.opening = opening;
            this.scenario = scenario;
            live = receipt = new Capture(Guid.NewGuid());
            original = live.Id;
            owner = new CaptureOwner(original, id => {
                var task = Close(id);
                effect = task;
                return task;
            }, id => {
                var task = Open(id);
                effect = task;
                return task;
            },Inspect);
            Ticket = owner.Snapshot().Active!.Value;
        }

        async Task<CloseEvidence> Close(Guid id)
        {
            closes++;
            if (!opening && closes == 1) await finished.Task;
            if (live == null || live.Id != id || !ReferenceEquals(live,receipt))
                return CloseEvidence.Occupied;
            if (closes == 1 && !opening && scenario is "retained" or "lost receipt")
                return CloseEvidence.Unknown;
            live = receipt = null;
            return CloseEvidence.Absent;
        }

        async Task<bool> Open(Guid id)
        {
            starts++;
            if (opening && starts == 1)
            {
                candidate = id;
                await finished.Task;
            }
            if (live != null) return false;
            live = receipt = new Capture(id);
            return true;
        }

        Task<Observation> Inspect(Guid check)
        {
            reads++;
            Observation seen = scenario == "no observer" ? new(check,Presence.Unknown) :
                live == null ? new(check,Presence.Absent) :
                ReferenceEquals(live,receipt) ? new(check,Presence.Owned,live.Id,true) :
                new(check,Presence.Occupied,live.Id);
            return Task.FromResult(seen);
        }

        public void Submit(Guid request, CancellationToken wait)
        {
            reply = owner.Request(request,true,wait);
            Require(reply != null && !reply.IsCompleted && closes == 1 && starts == (opening ? 1 : 0),
                "No pending operation at caller loss");
        }

        public async Task<CapturePhase> Recover()
        {
            Require(await reply! == CapturePhase.Blocked && owner.Reconcile() == null && reads == 0 &&
                owner.Request(Ticket,true) == null && owner.IdleTicket() == null,
                "Caller loss alone allowed a change");
            string action = opening ? "start" : "cleanup";
            if (scenario == "unfinished")
            {
                Require(!finished.Task.IsCompleted && owner.Reconcile() == null,"Pending operation reused");
                Console.WriteLine($"{action} | unfinished | Blocked before observation");
                return CapturePhase.Blocked;
            }

            // Release the helper's own operation independently of any caller reply.
            finished.SetResult(true);
            // The gate above unblocks the backend, whose async completion may follow later.
            // Wait for that exact task, never infer completion from a delay or a missing caller.
            await effect!.WaitAsync(TimeSpan.FromSeconds(5));
            if (scenario is "absent" or "name taken") live = null;
            if (scenario == "foreign") live = new Capture(Guid.NewGuid());
            if (scenario == "same ID") live = new Capture(opening ? candidate : original);
            if (scenario == "lost receipt") receipt = null;
            var before = live;
            var check = owner.Reconcile();
            Require(check != null,"No fresh observation after backend completion");
            var state = await check!;
            Require(reads == 1 && starts == (opening ? 1 : 0) && closes == 1 &&
                ReferenceEquals(live,before) && owner.Request(Ticket,false) == null,"Automatic replay");
            if (scenario is "absent" or "name taken")
            {
                var permit = owner.IdleTicket();
                Require(state == CapturePhase.Idle && permit != null,"Absence not established");
                if (scenario == "name taken") live = new Capture(Guid.NewGuid());
                var occupant = live;
                var attempts = new Task<CapturePhase>?[64];
                Parallel.For(0,attempts.Length,i => attempts[i] = owner.Start(permit!.Value));
                Require(attempts.Count(t=>t != null) == 1 && starts == (opening ? 2 : 1),"Duplicate start");
                state = await attempts.Single(t=>t != null)!;
                Require(occupant == null ? state == CapturePhase.Active && live != null :
                    state == CapturePhase.Blocked && ReferenceEquals(occupant,live),"Exclusive start violated");
            }
            else if (scenario == "retained")
            {
                Require(state == CapturePhase.Active && owner.Snapshot().Active != Ticket &&
                    live != null && ReferenceEquals(live,receipt),"Lost verified capture");
            }
            else Require(state == CapturePhase.Blocked && owner.IdleTicket() == null,"Unproven ownership");
            Console.WriteLine($"{action} | {scenario} | after check={await check!} final={state} starts={starts} closes={closes}");
            return state;
        }

        public void Replay(Guid old)
        {
            var snapshot = owner.Snapshot();
            var before = live;
            int operations = starts + closes;
            Require(old == Ticket && owner.Request(old,true) == null && owner.Start(old) == null &&
                owner.Snapshot() == snapshot && ReferenceEquals(live,before) && starts + closes == operations,
                "Late caller affected the new lifetime");
        }
    }

    // Contrast an owner that lives in the child. The parent plays a tiny backend
    // with a queue. It has no copy of the child's capture record.
    static int SimulatedOwner()
    {
        var noReply = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
        var owner = new CaptureOwner(Guid.NewGuid(), _ => Task.FromResult(CloseEvidence.Absent), id => {
            Console.WriteLine(id.ToString("N"));
            return noReply.Task;
        });
        var result = owner.Request(owner.Snapshot().Active!.Value,true);
        Require(result != null && !result.IsCompleted && owner.Snapshot().Phase == CapturePhase.Opening,
            "Child did not submit its start");
        if (Console.ReadLine() == "pause")
        {
            Console.WriteLine("waiting");
            Console.ReadLine();
        }
        return 0;
    }

    static async Task LoseOwner(bool pause)
    {
        var info = new ProcessStartInfo(Path.Combine(AppContext.BaseDirectory,"Trial.exe")) {
            UseShellExecute = false, CreateNoWindow = true, RedirectStandardInput = true,
            RedirectStandardOutput = true, ArgumentList = { "simulated-owner" }
        };
        using var child = Process.Start(info) ?? throw new IOException("Owner launch failed");
        using var input = child.StandardInput;
        input.AutoFlush = true;
        try
        {
            var request = await child.StandardOutput.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(8));
            Require(Guid.TryParseExact(request,"N",out var queued) && queued != Guid.Empty,"Missing owner request");
            input.WriteLine(pause ? "pause" : "exit");
            if (pause) Require(await child.StandardOutput.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(5)) == "waiting" &&
                !child.HasExited,"Owner not waiting");
            else Require(child.WaitForExit(5000) && child.ExitCode == 0,"Expected owner exit");

            // Independent branches from the same observed submission. Only this simulated
            // backend can attest that all prior work drained and create exclusively.
            bool exited = child.HasExited;
            foreach (string outcome in new[]{"pending","no record","applied","discarded","name taken"})
            {
                Guid? live = null;
                bool drained = false;
                bool CanRequest() => exited && drained && live == null;
                Require(!CanRequest(),"Empty slot alone allowed restart");
                if (outcome == "applied") live = queued;
                drained = outcome is "applied" or "discarded" or "name taken";
                bool eligible = CanRequest();
                if (outcome == "name taken") live = Guid.NewGuid();
                Guid? before = live;
                bool opened = eligible && live == null;
                if (opened) live = Guid.NewGuid();
                Require(opened == (exited && outcome == "discarded") && (!opened ? before == live : live != queued),
                    "Unexpected takeover after owner loss");
                Console.WriteLine($"Owner exited={exited} | backend={outcome} | eligible={eligible} opened={opened}");
            }
        }
        finally
        {
            input.Close();
            Require(child.WaitForExit(5000) && child.ExitCode == 0,"Owner failed to exit");
        }
    }

    static async Task SurviveCaller()
    {
        string[] scenarios = ["unfinished","absent","retained","lost receipt","foreign","same ID","no observer","name taken"];
        foreach (bool pause in new[]{false,true})
        {
            var cases = new[]{false,true}.SelectMany(opening =>
                scenarios.Select(scenario=>new SurvivorCase(opening,scenario))).ToArray();
            var info = new ProcessStartInfo(Path.Combine(AppContext.BaseDirectory,"Trial.exe")) {
                UseShellExecute = false, CreateNoWindow = true, RedirectStandardInput = true,
                RedirectStandardOutput = true, ArgumentList = { "simulated-caller" }
            };
            using var child = Process.Start(info) ?? throw new IOException("Caller launch failed");
            using var input = child.StandardInput;
            input.AutoFlush = true;
            using var wait = new CancellationTokenSource();
            async Task<string> Read() => await child.StandardOutput.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(8))
                ?? throw new IOException("Missing caller message");
            try
            {
                input.WriteLine(string.Join(" ",cases.Select(c=>c.Ticket.ToString("N"))));
                var submitted = (await Read()).Split(' ');
                Require(submitted.Length == cases.Length,"Incomplete batch");
                for (int i = 0; i < cases.Length; i++)
                    cases[i].Submit(Guid.ParseExact(submitted[i],"N"),wait.Token);
                input.WriteLine(pause ? "pause" : "exit");
                if (pause) Require(await Read() == "waiting" && !child.HasExited,"Caller not waiting");
                else Require(child.WaitForExit(5000) && child.ExitCode == 0,"Caller still alive");
                Console.WriteLine(pause ? "Caller alive and paused" : "Caller exited normally without a completion report");
                wait.Cancel();
                int active = 0;
                foreach (var item in cases)
                    if (await item.Recover() == CapturePhase.Active) active++;
                if (pause)
                {
                    Require(!child.HasExited,"Lost paused caller");
                    input.WriteLine("resume");
                    submitted = (await Read()).Split(' ');
                    Require(submitted.Length == cases.Length,"Incomplete late batch");
                }
                for (int i = 0; i < cases.Length; i++) cases[i].Replay(Guid.ParseExact(submitted[i],"N"));
                Console.WriteLine($"Scenarios={cases.Length} active={active} blocked={cases.Length-active} " +
                    $"retired requests refused={cases.Length} replay source={(pause ? "resumed caller" : "saved batch")}");
            }
            finally
            {
                input.Close();
                Require(child.WaitForExit(5000) && child.ExitCode == 0,"Child did not finish normally");
            }
            await LoseOwner(pause);
        }
    }
}
