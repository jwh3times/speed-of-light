// Throwaway #224. Terminate only the pinned child that this disposable broker launched.
// The collector has no chance to run its console handler. Never stop ETW by name.
using System;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Threading.Tasks;

static partial class Trial
{
    // The guest launcher outlives the 21-second WARP fixture and the broker.
    static int CrashClient(string name, bool owner = false)
    {
        Require(Guid.TryParseExact(name,"N",out _),"Bad trial name");
        int code = Filtered(name + (owner ? " owner" : " crash"));
        Require(code == 0,"Filtered client failed");
        uint primary = Query(RecoveryTrace(name,"guard")).error;
        uint peer = Query(Name + ".Peer." + name).error;
        Console.WriteLine($"Final guest query after workload: primary={primary} peer={peer}");
        Require((primary == 0 || primary == 4201) && peer == 4201,"Inconclusive final query");
        return primary == 0 ? 42 : 0;
    }

    static void RefuseOccupied(string name, string trace, int target)
    {
        try
        {
            CheckRestart(name,"control");
            throw new InvalidOperationException("Restart accepted the occupied trace");
        }
        catch (InvalidOperationException ex) when (ex.Message == "Trace still present. No takeover.") { }
        try
        {
            CaptureArgs(target,trace,5);
            throw new InvalidOperationException("Launch accepted the occupied trace");
        }
        catch (InvalidOperationException ex) when (ex.Message == "Trace occupied or cannot establish absence. No takeover.") { }
        Require(Query(trace).error == 0,"Lost trace during refusal");
        Console.WriteLine("Both restart and capture preflight refused the occupied name");
    }

    static async Task CollectorCrash(string name, string mode, int target, StreamWriter client)
    {
        DisposableOnly(name,mode);
        using var self = Process.GetCurrentProcess();
        Require(self.SessionId == 0 && mode is "crash-display" or "crash-presents","Guest service only");
        string trace = RecoveryTrace(name,"guard");
        string competing = Name + ".Peer." + name;
        using var peer = Collect(target,competing,12,presentsOnly:true);
        var peerCsv = peer.StandardOutput.ReadToEndAsync();
        var peerErrors = peer.StandardError.ReadToEndAsync();
        Rights(peer,true,"independent collector");
        var total = Stopwatch.StartNew();
        while (!peer.HasExited && Query(competing).error != 0 && total.ElapsedMilliseconds < 2000)
            await Task.Delay(25);
        CheckRestart(name,"initial");
        using var primary = Collect(target,trace,5,presentsOnly:mode=="crash-presents");
        var csv = primary.StandardOutput.ReadToEndAsync();
        var errors = primary.StandardError.ReadToEndAsync();
        Rights(primary,true,"primary collector");
        var active = Stopwatch.StartNew();
        int flushes = 0;
        while (!primary.HasExited && active.ElapsedMilliseconds < 1300)
        {
            if (Query(trace).error == 0 && Query(trace,true).error == 0) flushes++;
            await Task.Delay(50);
        }
        Require(!primary.HasExited && !peer.HasExited && primary.Id != peer.Id &&
            flushes > 0 && Query(trace).error == 0 && Query(competing).error == 0,
            "Need two live collectors and traces");
        Console.WriteLine($"{mode} fault at {active.ElapsedMilliseconds} ms, flushes={flushes}, both traces live");
        primary.Kill();
        Require(primary.WaitForExit(2000) && primary.ExitCode != 0,"Missing abrupt collector exit");
        var afterExit = Stopwatch.StartNew();
        uint initial = Query(trace).error;
        await client.WriteLineAsync("collector unavailable");
        int discarded = (await csv).Split('\n',StringSplitOptions.RemoveEmptyEntries).Skip(1).Count();
        await errors;
        Console.WriteLine($"Primary exit={primary.ExitCode} immediate query={initial} rows discarded={discarded}");
        Require(initial == 0 || initial == 4201,"Cannot inspect primary");
        if (initial == 0) RefuseOccupied(name,trace,target);
        long absent = initial == 4201 ? 0 : -1;
        int checks = 0;
        while (afterExit.ElapsedMilliseconds < 8000)
        {
            Require(!peer.HasExited && Query(competing).error == 0,"Peer interrupted");
            uint state = Query(trace).error;
            Require(state == 4201 || (state == 0 && absent < 0),"Unexpected primary state");
            if (state == 4201 && absent < 0) absent = afterExit.ElapsedMilliseconds;
            checks++;
            await Task.Delay(50);
        }
        uint late = Query(trace).error;
        Console.WriteLine($"After {afterExit.ElapsedMilliseconds} ms: primary={late} first absence={absent} ms peer checks={checks}");
        if (late == 0) RefuseOccupied(name,trace,target);
        else
        {
            Require(late == 4201,"Unknown primary state");
            CheckRestart(name,"after disappearance");
        }
        Require(peer.WaitForExit(7000),"Peer timeout");
        var lines = (await peerCsv).Split('\n',StringSplitOptions.TrimEntries | StringSplitOptions.RemoveEmptyEntries);
        var warnings = await peerErrors;
        int id = Array.IndexOf(lines.FirstOrDefault()?.Split(',') ?? [],"ProcessID");
        Console.WriteLine($"Peer rows={lines.Length-1} exit={peer.ExitCode} elapsed={total.ElapsedMilliseconds} ms after={Query(competing).error}");
        Require(id >= 0 && lines.Length > 1 && lines.Skip(1).All(l => l.Split(',')[id] == target.ToString()) &&
            !warnings.Contains("lost",StringComparison.OrdinalIgnoreCase) &&
            !warnings.Contains("overflow",StringComparison.OrdinalIgnoreCase) &&
            total.ElapsedMilliseconds >= 11500 && peer.ExitCode == 0 && Query(competing).error == 4201,
            "Peer did not complete independently");
        Console.WriteLine($"Crash observation complete at {afterExit.ElapsedMilliseconds} ms after primary exit, primary={Query(trace).error}");
    }
}
