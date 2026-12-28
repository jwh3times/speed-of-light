// Disposable #224. Fault injection only in the temporary SCM broker.
// A short-lived LocalService child owns the console, both pipes and its collector.
using System;
using System.Diagnostics;
using System.IO;
using System.IO.Pipes;
using System.Security.Cryptography;
using System.Security.Principal;
using System.Text;
using System.Threading.Tasks;

static partial class Trial
{
    const int SimulatedExit = 73;
    static string RecoveryTrace(string name, string round) => Name + ".Recovery." + name + "." + round;

    static void CheckRestart(string name, string round)
    {
        Require(Guid.TryParseExact(name,"N",out _), "Expected fresh trial ID");
        foreach (var previous in new[]{"timer","guard"})
            Require(Query(RecoveryTrace(name,previous)).error == 4201, "Trace still present. No takeover.");
        Require(Query(Name + ".Peer." + name).error == 0, "Missing independent trace");
        Console.WriteLine($"{round} check: both recovery traces absent, peer active");
    }

    // Desktop negative control. Even a matching trace name cannot prove ownership.
    static async Task OccupiedRecovery(int target, long birth)
    {
        using var self = Process.GetCurrentProcess();
        Verify(self,Birth(self),"occupancy trial",true);
        using var who = WindowsIdentity.GetCurrent();
        using var game = CheckGame(target,birth,who.User!.Value,self.SessionId,true);
        using var pin = File.Open(ConsolePath,FileMode.Open,FileAccess.Read,FileShare.Read);
        Require(Convert.ToHexString(SHA256.HashData(pin)) == Pin,"Digest mismatch");
        string name = Guid.NewGuid().ToString("N");
        foreach (var round in new[]{"timer","guard"})
        {
            string trace = RecoveryTrace(name,round);
            Require(Live(game), "Fixture exited");
            using var other = Collect(target,trace,4);
            var csv = other.StandardOutput.ReadToEndAsync();
            var errors = other.StandardError.ReadToEndAsync();
            Verify(other,Birth(other),"competing owner",true);
            try
            {
                await Task.Delay(1000);
                Require(!other.HasExited && Query(trace).error == 0, "No occupied trace");
                try
                {
                    CheckRestart(name,"control");
                    throw new InvalidOperationException("Restart accepted an occupied name");
                }
                catch (InvalidOperationException e) when (e.Message == "Trace still present. No takeover.")
                {
                    Console.WriteLine($"{round} collision rejected before launch");
                }
                await Task.Delay(1000);
                Require(!other.HasExited && Query(trace).error == 0, "Competing trace interrupted");
            }
            finally { Require(other.WaitForExit(6000), "Competing collector did not finish"); }
            var warnings = await errors;
            int rows = (await csv).Split('\n',StringSplitOptions.RemoveEmptyEntries).Length - 1;
            Require(rows > 0 && other.ExitCode == 0 && Query(trace).error == 4201 && Live(game) &&
                !warnings.Contains("overflow",StringComparison.OrdinalIgnoreCase) &&
                !warnings.Contains("lost",StringComparison.OrdinalIgnoreCase), "Competing collector failed");
            Console.WriteLine($"{round} owner survived rejection and finished on its timer, rows={rows}, trace absent");
        }
    }

    static async Task InterruptBroker(Process self, string name, string round, int target, Func<Task> confirm)
    {
        using var guard = Start(Environment.ProcessPath!,false,"display-guardian",name,round,
            target.ToString(),self.Id.ToString(),Birth(self).ToString());
        string trace = RecoveryTrace(name,round);
        var clock = Stopwatch.StartNew();
        long active = -1;
        while (!guard.HasExited && clock.ElapsedMilliseconds < 6000)
        {
            await confirm();
            if (Query(trace).error == 0)
            {
                if (active < 0) active = clock.ElapsedMilliseconds;
                if (clock.ElapsedMilliseconds - active >= 1000)
                {
                    Require(!guard.HasExited && Query(Name + ".Peer." + name).error == 0, "Missing peer or helper");
                    Console.WriteLine($"{round} broker exits with both traces active. No service cleanup.");
                    // Deliberately bypass the service's finally blocks. Only this process exits.
                    Environment.Exit(SimulatedExit);
                }
            }
            await Task.Delay(100);
        }
        throw new IOException("Guardian did not establish a live trace");
    }

    static async Task Guardian(string name, string round, int target, int broker, long birth)
    {
        using var self = Process.GetCurrentProcess();
        bool joint = round is "display" or "presents";
        if (joint) DisposableOnly(name,round);
        Require(self.SessionId == 0 && Environment.ProcessPath == GuestDir + "Trial.exe" &&
            Guid.TryParseExact(name,"N",out _) && (joint || round is "timer" or "guard"), "Invalid helper context");
        Rights(self,true,"guardian");
        using var log = File.CreateText(GuestDir + @"evidence\" + round + ".txt");
        log.AutoFlush = true;
        Console.SetOut(log);
        Console.SetError(log);
        try
        {
            Rights(self,true,"guardian");
            using var parent = OpenProcess(0x1000,false,broker);
            Require(!parent.IsInvalid && GetProcessTimes(parent,out long started,out _,out _,out _) &&
                started == birth && Live(parent), "Broker instance unavailable");
            using var pin = File.Open(ConsolePath,FileMode.Open,FileAccess.Read,FileShare.Read);
            Require(Convert.ToHexString(SHA256.HashData(pin)) == Pin,"Digest mismatch");
            string trace = RecoveryTrace(name,round);
            string peer = Name + ".Peer." + name;
            using var data = new AnonymousPipeServerStream(PipeDirection.In,HandleInheritability.Inheritable);
            using var diagnostics = new AnonymousPipeServerStream(PipeDirection.In,HandleInheritability.Inheritable);
            var cmd = new StringBuilder($"\"{ConsolePath}\" " + string.Join(" ",CaptureArgs(target,trace,5,
                presentsOnly: round == "presents")));
            Require(Live(parent), "Broker gone before launch");
            uint launch = LaunchGroup(cmd,data.ClientSafePipeHandle,diagnostics.ClientSafePipeHandle,
                out var handle,out int group);
            using var leader = handle;
            Require(launch == 0 && group > 0 && !leader.IsInvalid,$"Group launch failed {launch}");
            data.DisposeLocalCopyOfClientHandle();
            diagnostics.DisposeLocalCopyOfClientHandle();
            using var pm = Process.GetProcessById(group);
            using var stdout = new StreamReader(data);
            using var stderr = new StreamReader(diagnostics);
            var csv = stdout.ReadToEndAsync();
            var errors = stderr.ReadToEndAsync();
            Rights(pm,true,"collector");
            int flushes = 0;
            uint loss = 0;
            var clock = Stopwatch.StartNew();
            if (joint)
                File.WriteAllText(Participants,$"{broker} {birth} {self.Id} {Birth(self)} {pm.Id} {Birth(pm)}");
            while ((joint || Live(parent)) && !pm.HasExited && clock.ElapsedMilliseconds < 6500)
            {
                if (joint && File.Exists(ExitMarker))
                {
                    Console.WriteLine($"Helper leaving without signalling or draining. Flushes={flushes}");
                    Environment.Exit(HelperExit);
                }
                if (clock.ElapsedMilliseconds >= 50L * flushes && Query(trace,true).error == 0)
                    flushes++;
                await Task.Delay(10);
            }
            Require(!joint, "Missed joint exit");
            var cleanup = Stopwatch.StartNew();
            Require(GetExitCodeProcess(parent.DangerousGetHandle(),out int code) && code == SimulatedExit,
                "Did not observe expected broker exit");
            Require(!pm.HasExited && Query(trace).error == 0 && Query(peer).error == 0,
                "Missing collector or trace after broker exit");
            Console.WriteLine($"{round} observed broker exit {code} at {clock.ElapsedMilliseconds} ms, collector and both traces live");
            uint signal = round == "guard" ? BreakGroup(leader,group) : uint.MaxValue;
            if (round == "guard") Console.WriteLine($"Group signal result={signal}");
            while (!pm.HasExited && cleanup.ElapsedMilliseconds < 7000)
            {
                var query = Query(trace);
                if (query.error == 0) loss |= query.events | query.buffers;
                await Task.Delay(10);
            }
            Require(pm.WaitForExit(1000), "Collector timer failed");
            uint after = Query(trace).error;
            long elapsed = cleanup.ElapsedMilliseconds;
            int rows = (await csv).Split('\n',StringSplitOptions.RemoveEmptyEntries).Length - 1;
            var warnings = await errors;
            Console.WriteLine($"{round} observed cleanup after {elapsed} ms, exit={pm.ExitCode} trace={after} peer={Query(peer).error} rows discarded={rows}");
            Require(pm.ExitCode == 0 && after == 4201 && Query(peer).error == 0 && rows > 0 && flushes > 0 &&
                (round == "timer" || signal == 0) && loss == 0 &&
                !warnings.Contains("overflow",StringComparison.OrdinalIgnoreCase) &&
                !warnings.Contains("lost",StringComparison.OrdinalIgnoreCase), "Unreliable recovery");
            Console.WriteLine($"{round} recovery confirmed");
        }
        catch (Exception ex)
        {
            Console.WriteLine(ex.Message);
            Environment.ExitCode = 1;
        }
    }
}
