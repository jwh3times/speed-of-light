// Disposable #224. Observe controller death without inheriting the session or reader pipes.
using System;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Security.Cryptography;
using System.Threading.Tasks;

static partial class Trial
{
    static async Task<string> ReadDxgiMarker(Process child, int target)
    {
        while (await child.StandardError.ReadLineAsync() is string line)
            if (line.Trim() == $"SOL224 DXGI {target}") return "ready";
        throw new IOException("No target event before EOF");
    }

    // A matching GUID is evidence for this experiment only. It grants no control.
    static bool OriginalTrace(string trace, Guid id)
    {
        var p = Properties();
        uint status = ControlTraceW(0,trace,p,0);
        if (status == 4201) return false;
        Require(status == 0 && new Guid(p.AsSpan(24,16)) == id,$"Cannot identify trace, query={status}");
        return true;
    }

    static async Task OwnerRestart(string name, int target, StreamWriter client, bool rescue)
    {
        var parts = File.ReadAllText(Participants).Split(' ');
        string trace = RecoveryTrace(name,"guard");
        Require(int.Parse(parts[5]) == target && Query(Name + ".Peer." + name).error == 0,
            "Lost original workload or peer");
        Guid original = Guid.ParseExact(parts[4],"N");
        if (rescue)
        {
            Guid next = CurrentId(trace);
            Require(next != original && File.Exists(Refused),"Missing replacement at restart");
            RefuseOccupied(name,trace,target);
            Require(CurrentId(trace) == next,"Replacement changed during restart");
            Console.WriteLine("Restart refused replacement, GUID unchanged");
            await client.WriteLineAsync("occupied");
            return;
        }
        bool occupied = OriginalTrace(trace,original);
        if (occupied) RefuseOccupied(name,trace,target);
        else CheckRestart(name,"after owner loss");
        string status = occupied ? "occupied" : "absent";
        Console.WriteLine($"Restart preflight {status}, peer active");
        await client.WriteLineAsync(status);
    }

    static async Task OwnerWitness(string name, string mode, int target)
    {
        DisposableOnly(name,mode);
        using var log = File.CreateText(GuestDir + @"evidence\witness.txt");
        log.AutoFlush = true;
        Console.SetOut(log);
        Console.SetError(log);
        try
        {
            using var self = Process.GetCurrentProcess();
            Rights(self,true,"witness");
            using var pin = File.Open(ConsolePath,FileMode.Open,FileAccess.Read,FileShare.Read);
            Require(Convert.ToHexString(SHA256.HashData(pin)) == Pin,"Peer digest mismatch");
            string competing = Name + ".Peer." + name, trace = RecoveryTrace(name,"guard");
            int seconds = RescueMode(mode) ? 17 : 14;
            using var peer = Collect(target,competing,seconds,presentsOnly:true);
            var csv = peer.StandardOutput.ReadToEndAsync();
            var errors = peer.StandardError.ReadToEndAsync();
            Rights(peer,true,"independent collector");
            var clock = Stopwatch.StartNew();
            while (!File.Exists(Participants) && clock.ElapsedMilliseconds < 4500)
                await Task.Delay(25);
            await Task.Delay(100);
            var parts = File.ReadAllText(Participants).Split(' ');
            using var broker = ObserveInstance(parts,0);
            using var reader = ObserveInstance(parts,2);
            Guid id = Guid.ParseExact(parts[4],"N");
            Require(int.Parse(parts[5]) == target && OriginalTrace(trace,id) &&
                Query(competing).error == 0 && !peer.HasExited,"Missing active traces");
            File.WriteAllText(ExitMarker,"ready");
            Require(WaitForSingleObject(broker,5500) == 0 &&
                GetExitCodeProcess(broker.DangerousGetHandle(),out int code) && code == SimulatedExit,
                "No confirmed controller exit");
            var elapsed = Stopwatch.StartNew();
            if (RescueMode(mode))
                await ObserveRescue(trace,id,target,reader,peer,competing,elapsed);
            else
                await ObserveOrphan();

            async Task ObserveOrphan()
            {
                bool live = OriginalTrace(trace,id), exited = false;
                Console.WriteLine($"Service exit confirmed, original trace={live} reader live={Live(reader)}");
                do
                {
                    Require(!peer.HasExited && Query(competing).error == 0,"Peer interrupted");
                    bool now = OriginalTrace(trace,id);
                    Require(live || !now,"Trace reappeared");
                    if (live && !now) Console.WriteLine($"Trace absent at {elapsed.ElapsedMilliseconds} ms");
                    live = now;
                    if (!exited && WaitForSingleObject(reader,0) == 0)
                    {
                        Require(GetExitCodeProcess(reader.DangerousGetHandle(),out int result),"Missing reader exit code");
                        Console.WriteLine($"Reader exit={result} observed at {elapsed.ElapsedMilliseconds} ms, original trace={live}");
                        exited = true;
                    }
                    await Task.Delay(50);
                } while (elapsed.ElapsedMilliseconds < 8500);
                Require(exited,"Reader survived its deadline");
                Console.WriteLine($"Original trace={OriginalTrace(trace,id)} at {elapsed.ElapsedMilliseconds} ms, peer active");
            }
            Require(peer.WaitForExit(11500),"Peer timeout");
            var lines = (await csv).Split('\n',StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);
            int pid = Array.IndexOf(lines.FirstOrDefault()?.Split(',') ?? [],"ProcessID");
            var warnings = await errors;
            Console.WriteLine($"Peer rows={lines.Length-1} exit={peer.ExitCode} elapsed={clock.ElapsedMilliseconds} ms after={Query(competing).error}");
            Require(peer.ExitCode == 0 && clock.ElapsedMilliseconds >= seconds*1000-500 && Query(competing).error == 4201 &&
                pid >= 0 && lines.Length > 1 && lines.Skip(1).All(l=>l.Split(',')[pid] == target.ToString()) &&
                !warnings.Contains("lost",StringComparison.OrdinalIgnoreCase) && !warnings.Contains("overflow",StringComparison.OrdinalIgnoreCase),
                "Peer data missing or unreliable");
            Console.WriteLine("Owner loss confirmed");
        }
        catch (Exception e) { Console.WriteLine(e); Environment.ExitCode = 1; }
    }
}
