// Throwaway #224. Only inside a disposable hosted guest. No stop by name,
// no inherited collector handles in the witness, no kill or recovery by PID.
using System;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Threading.Tasks;
using Microsoft.Win32.SafeHandles;

static partial class Trial
{
    const string Participants = GuestDir + @"evidence\participants.txt";
    const string ExitMarker = GuestDir + @"evidence\exit";
    const int HelperExit = 74;

    static void DisposableOnly(string name, string mode)
    {
        Require(Guid.TryParseExact(name,"N",out _) && (ViewerMode(mode) || RescueMode(mode) || mode is "display" or "presents" or "crash-display" or "crash-presents" or "owned-display" or "owned-presents" or "owner-display" or "owner-presents") &&
            Environment.ProcessPath == GuestDir + "Trial.exe" &&
            File.ReadAllText(GuestDir + "disposable.txt") == $"{name} {mode}", "Disposable guest required");
    }

    static async Task JointLoss(Process self, string name, string mode, int target)
    {
        DisposableOnly(name,mode);
        Require(!File.Exists(ExitMarker) && !File.Exists(Participants), "Guest must be fresh");
        using var witness = Start(Environment.ProcessPath!,false,"guest-witness",name,mode,target.ToString());
        var clock = Stopwatch.StartNew();
        while (!witness.HasExited && Query(Name + ".Peer." + name).error != 0 && clock.ElapsedMilliseconds < 4000)
            await Task.Delay(25);
        Require(!witness.HasExited && Query(Name + ".Peer." + name).error == 0, "Missing peer");
        using var helper = Start(Environment.ProcessPath!,false,"display-guardian",name,mode,
            target.ToString(),self.Id.ToString(),Birth(self).ToString());
        while (!witness.HasExited && clock.ElapsedMilliseconds < 10000)
        {
            if (File.Exists(ExitMarker))
            {
                Console.WriteLine("Broker leaving without cleanup");
                Environment.Exit(SimulatedExit);
            }
            await Task.Delay(10);
        }
        throw new IOException("No coordinated exit");
    }

    [DllImport("kernel32.dll")]
    static extern uint WaitForSingleObject(SafeProcessHandle process, uint milliseconds);

    static SafeProcessHandle ObserveInstance(string[] parts, int index)
    {
        var p = OpenProcess(0x101000,false,int.Parse(parts[index])); // synchronize and limited query only
        Require(!p.IsInvalid && GetProcessTimes(p,out long birth,out _,out _,out _) &&
            birth == long.Parse(parts[index+1]) && Live(p), "Missing original instance");
        return p;
    }

    static async Task Witness(string name, string mode, int target)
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
            string competing = Name + ".Peer." + name, trace = RecoveryTrace(name,mode);
            using var peer = Collect(target,competing,12,presentsOnly:true);
            var csv = peer.StandardOutput.ReadToEndAsync();
            var errors = peer.StandardError.ReadToEndAsync();
            Rights(peer,true,"independent collector");
            var clock = Stopwatch.StartNew();
            while ((!File.Exists(Participants) || Query(trace).error != 0) && clock.ElapsedMilliseconds < 4500)
                await Task.Delay(25);
            await Task.Delay(1000);
            var parts = File.ReadAllText(Participants).Split(' ');
            using var broker = ObserveInstance(parts,0);
            using var helper = ObserveInstance(parts,2);
            using var collector = ObserveInstance(parts,4);
            Require(Query(trace).error == 0 && Query(competing).error == 0 && !peer.HasExited,
                "Expected two live traces");
            Console.WriteLine($"Both traces active. Primary mode={mode}. Releasing both owners.");
            File.WriteAllText(ExitMarker,"exit");
            // Exit codes can be visible before both final timestamps are available.
            Require(WaitForSingleObject(broker,2000) == 0 && WaitForSingleObject(helper,2000) == 0,
                "Missing signalled process handles");
            var observed = Stopwatch.StartNew();
            Require(GetExitCodeProcess(broker.DangerousGetHandle(),out int b) && b == SimulatedExit &&
                GetExitCodeProcess(helper.DangerousGetHandle(),out int h) && h == HelperExit,
                "Did not observe both exits");
            Require(GetProcessTimes(broker,out long b1,out long t1,out _,out _) && t1 > b1,"Invalid broker exit time");
            Require(GetProcessTimes(helper,out long b2,out long t2,out _,out _) && t2 > b2,"Invalid helper exit time");
            Console.WriteLine($"Exit separation={Math.Abs(t1-t2)/10000.0:F2} ms");
            Require(Math.Abs(t1-t2) <= 1000000, "Exits more than 100 ms apart");
            Console.WriteLine($"After both exits: primary live={Live(collector)} trace={Query(trace).error} peer={Query(competing).error}");
            long gone = -1, absent = -1;
            int checks = 0;
            while (observed.ElapsedMilliseconds < 8000)
            {
                Require(!peer.HasExited && Query(competing).error == 0,"Peer interrupted");
                checks++;
                if (gone < 0 && WaitForSingleObject(collector,0) == 0) gone = observed.ElapsedMilliseconds;
                uint status = Query(trace).error;
                Require(status == 0 || status == 4201,"Trace status unknown");
                if (absent < 0 && status == 4201) absent = observed.ElapsedMilliseconds;
                if (gone >= 0 && absent >= 0) break;
                await Task.Delay(20);
            }
            Require(GetExitCodeProcess(collector.DangerousGetHandle(),out int code),"Missing collector exit code");
            Console.WriteLine($"Primary exit={code} gone={gone} ms trace absent={absent} ms peer checks={checks}");
            Require(peer.WaitForExit(14000),"Peer timeout");
            var lines = (await csv).Split('\n',StringSplitOptions.TrimEntries | StringSplitOptions.RemoveEmptyEntries);
            int id = Array.IndexOf(lines.FirstOrDefault()?.Split(',') ?? [],"ProcessID");
            var warnings = await errors;
            Console.WriteLine($"Peer rows={lines.Length-1} exit={peer.ExitCode} elapsed={clock.ElapsedMilliseconds} ms after={Query(competing).error} primary after={Query(trace).error}");
            Require(id >= 0 && lines.Length > 1 && lines.Skip(1).All(l => l.Split(',')[id] == target.ToString()) &&
                !warnings.Contains("lost",StringComparison.OrdinalIgnoreCase) &&
                !warnings.Contains("overflow",StringComparison.OrdinalIgnoreCase) &&
                clock.ElapsedMilliseconds >= 11500 && peer.ExitCode == 0 && Query(competing).error == 4201,
                "Independent peer did not finish normally");
            Require(gone >= 0 && absent >= 0 && code == 0 && Query(trace).error == 4201, "Unrecovered trace or collector. Discard VM.");
            Console.WriteLine("Joint loss confirmed");
        }
        catch (Exception e)
        {
            log.WriteLine(e);
            Environment.ExitCode = 1;
        }
    }
}
