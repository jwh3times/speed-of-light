// Disposable #224. Can a restricted survivor close only the original trace?
using System;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Threading.Tasks;
using Microsoft.Win32.SafeHandles;

static partial class Trial
{
    const string Armed = GuestDir + @"evidence\armed";
    const string Closed = GuestDir + @"evidence\closed";
    const string Replaced = GuestDir + @"evidence\replaced";
    const string Refused = GuestDir + @"evidence\refused";

    static bool RescueMode(string mode) => GapMode(mode) || mode is "rescue-display" or "rescue-presents";

    static Process StartRescue(string name, string mode, Process self, ulong control, Guid id)
    {
        var info = new ProcessStartInfo(Environment.ProcessPath!) {
            UseShellExecute = false, RedirectStandardInput = true,
            ArgumentList = { "guest-rescue", name, mode }
        };
        var helper = Process.Start(info) ?? throw new IOException("Missing helper");
        Rights(helper,true,"cleanup helper");
        // One handoff before the crash. No controller value in files or command lines.
        using (var channel = helper.StandardInput)
            channel.WriteLine($"{self.Id} {Birth(self)} {control} {id:N}");
        return helper;
    }

    static Guid CurrentId(string trace)
    {
        var p = Properties();
        Require(ControlTraceW(0,trace,p,0) == 0,"Expected a live named session");
        return new Guid(p.AsSpan(24,16));
    }

    static async Task Marker(string path, int timeout)
    {
        var clock = Stopwatch.StartNew();
        while (!File.Exists(path) && clock.ElapsedMilliseconds < timeout)
            await Task.Delay(15);
        Require(File.Exists(path),"Missing marker " + Path.GetFileName(path));
    }

    static async Task Rescue(string name, string mode)
    {
        DisposableOnly(name,mode);
        Require(RescueMode(mode),"Unexpected helper mode");
        using var log = File.CreateText(GuestDir + @"evidence\helper.txt");
        log.AutoFlush = true;
        Console.SetOut(log);
        Console.SetError(log);
        try
        {
            using var self = Process.GetCurrentProcess();
            Rights(self,true,"helper");
            var parts = (Console.ReadLine() ?? throw new IOException("Missing handoff")).Split(' ');
            using var broker = ObserveInstance(parts,0);
            ulong control = ulong.Parse(parts[2]);
            Guid id = Guid.ParseExact(parts[3],"N");
            string trace = RecoveryTrace(name,"guard");
            Require(control != 0 && id != Guid.Empty,"Invalid handoff");

            // Query the original controller value last. The query and stop are separate calls.
            bool Matches()
            {
                bool named = CurrentId(trace) == id;
                var state = Properties();
                uint status = ControlTraceW(control,null!,state,0);
                bool match = status == 0 && new Guid(state.AsSpan(24,16)) == id;
                Console.WriteLine($"Original GUID by name={named} by handle={match} handle query={status}");
                return named && match;
            }
            var simulation = GapMode(mode) ? new CleanupDecision() : null;
            Guid delayed = Guid.Empty;
            bool TryClose()
            {
                if (!Matches()) return false;
                if (simulation != null)
                {
                    // Copy only the decision. The live helper still performs one ordinary close.
                    delayed = simulation.Check(id);
                    Require(simulation.Claim(delayed),"Missing initial claim");
                    Console.WriteLine("Saved successful identity check for in-memory replay");
                }
                uint stop = ControlTraceW(control,null!,Properties(),1);
                Require(stop == 0,$"Helper stop failed {stop}");
                return true;
            }

            Require(Matches() && Live(broker),"Cannot arm against original live broker");
            File.WriteAllText(Armed,"ready");
            Require(WaitForSingleObject(broker,10000) == 0 &&
                GetExitCodeProcess(broker.DangerousGetHandle(),out int code) && code == SimulatedExit,
                "Broker did not exit abruptly");
            var elapsed = Stopwatch.StartNew();
            Require(TryClose() && Query(trace).error == 4201,"Original cleanup failed");
            Console.WriteLine($"Helper confirmed absence after {elapsed.ElapsedMilliseconds} ms");
            File.WriteAllText(Closed,"closed");

            await Marker(Replaced,6500);
            Guid other = CurrentId(trace);
            Require(other != id,"Original unexpectedly present");
            if (simulation != null)
            {
                // Read-only observation while the independent collector owns the new session.
                var state = Properties();
                uint status = ControlTraceW(control,null!,state,0);
                Guid observed = new Guid(state.AsSpan(24,16));
                Guid peer = CurrentId(Name + ".Peer." + name);
                Require(other != Guid.Empty && other != peer,"Ambiguous replacement identity");
                bool sameTarget = status == 0 && observed == other;
                Console.WriteLine($"Read-only query status={status} matches original={status == 0 && observed == id} matches replacement={sameTarget} matches peer={status == 0 && observed == peer}");
                simulation.Replay(delayed,other,sameTarget);
                Console.WriteLine("Decision replay complete, no stop sent");
            }
            else Require(!TryClose(),"Replacement mishandled");
            Require(CurrentId(trace) == other,"Replacement changed");
            Console.WriteLine("Stale cleanup refused, replacement GUID unchanged");
            File.WriteAllText(Refused,"refused");
        }
        catch (Exception e) { Console.WriteLine(e); Environment.ExitCode = 1; }
    }

    // The witness has no controller value. It only queries and launches a fresh stock console.
    static async Task ObserveRescue(string trace, Guid original, int target, SafeProcessHandle reader,
        Process peer, string competing, Stopwatch elapsed)
    {
        await Marker(Closed,2000);
        Require(Query(trace).error == 4201,"Observer still sees original");
        Console.WriteLine($"Witness confirmed absence after {elapsed.ElapsedMilliseconds} ms");
        Require(WaitForSingleObject(reader,4200) == 0,"Reader survived");
        Require(GetExitCodeProcess(reader.DangerousGetHandle(),out int exit),"Missing reader status");
        Console.WriteLine($"Reader exit={exit} observed by {elapsed.ElapsedMilliseconds} ms");
        Require(!peer.HasExited && Query(competing).error == 0,"Peer interrupted during cleanup");

        using var replacement = Collect(target,trace,8,presentsOnly:true);
        var duration = Stopwatch.StartNew();
        var csv = replacement.StandardOutput.ReadToEndAsync();
        var errors = replacement.StandardError.ReadToEndAsync();
        Rights(replacement,true,"same-name replacement");
        while (!replacement.HasExited && Query(trace).error == 4201 && duration.ElapsedMilliseconds < 1500)
            await Task.Delay(15);
        Guid next = CurrentId(trace);
        Require(next != original && !replacement.HasExited,"Missing distinct replacement");
        Console.WriteLine($"New GUID under same name at {elapsed.ElapsedMilliseconds} ms");
        File.WriteAllText(Replaced,"ready");
        await Marker(Refused,1500);
        Require(!replacement.HasExited && CurrentId(trace) == next,"Replacement lost at replay");
        while (!replacement.HasExited && duration.ElapsedMilliseconds < 10500)
        {
            Require(!peer.HasExited && Query(competing).error == 0,"Lost independent capture");
            await Task.Delay(50);
        }
        Require(replacement.HasExited,"Replacement timeout");
        var lines = (await csv).Split('\n',StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);
        var warnings = await errors;
        int pid = Array.IndexOf(lines.FirstOrDefault()?.Split(',') ?? [],"ProcessID");
        Console.WriteLine($"Replacement rows={lines.Length-1} exit={replacement.ExitCode} elapsed={duration.ElapsedMilliseconds} ms after={Query(trace).error}");
        Require(replacement.ExitCode == 0 && duration.ElapsedMilliseconds >= 7800 && Query(trace).error == 4201 &&
            pid >= 0 && lines.Length > 1 && lines.Skip(1).All(l=>l.Split(',')[pid] == target.ToString()) &&
            !warnings.Contains("lost",StringComparison.OrdinalIgnoreCase) && !warnings.Contains("overflow",StringComparison.OrdinalIgnoreCase),
            "Replacement interrupted or unreliable");
        Console.WriteLine("Replacement completed normally");
    }
}
