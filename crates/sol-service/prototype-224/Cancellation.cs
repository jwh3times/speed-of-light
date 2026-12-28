// Throwaway #224. The service owns just the group returned by LaunchGroup.
using System;
using System.Diagnostics;
using System.IO;
using System.IO.Pipes;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Security.Principal;
using System.Text;
using System.Threading.Tasks;
using Microsoft.Win32.SafeHandles;

static partial class Trial
{
    [DllImport(GuestDir + "Group224.dll", CharSet=CharSet.Unicode, ExactSpelling=true)]
    static extern uint LaunchGroup(StringBuilder command, SafePipeHandle output, SafePipeHandle errors,
        out SafeProcessHandle process, out int group);
    [DllImport(GuestDir + "Group224.dll", ExactSpelling=true)]
    static extern uint BreakGroup(SafeProcessHandle process, int group);

    // A different Windows session and independent timer. The broker can only observe this trace.
    static async Task IndependentPeer(string name, int target, long birth, int seconds)
    {
        Require(Guid.TryParseExact(name,"N",out _), "Expected fresh trial ID");
        using var self = Process.GetCurrentProcess();
        using var identity = WindowsIdentity.GetCurrent();
        Verify(self,Birth(self),"desktop peer launcher",true);
        using var game = CheckGame(target,birth,identity.User!.Value,self.SessionId,true);
        using var pin = File.Open(ConsolePath,FileMode.Open,FileAccess.Read,FileShare.Read);
        Require(Convert.ToHexString(SHA256.HashData(pin)) == Pin,"Digest mismatch");
        string trace = Name + ".Peer." + name;
        var clock = Stopwatch.StartNew();
        using var peer = Collect(target,trace,seconds);
        var csv = peer.StandardOutput.ReadToEndAsync();
        var errors = peer.StandardError.ReadToEndAsync();
        Verify(peer,Birth(peer),"independent collector",true);
        int observations = 0;
        uint loss = 0;
        long first = -1, last = -1;
        while (!peer.HasExited && clock.ElapsedMilliseconds < seconds*1000+4000)
        {
            var q = Query(trace);
            if (q.error == 0)
            {
                if (first < 0) first = clock.ElapsedMilliseconds;
                last = clock.ElapsedMilliseconds;
                observations++;
                loss |= q.events | q.buffers;
            }
            else Require(q.error == 4201 && (first < 0 || clock.ElapsedMilliseconds >= seconds*1000-200),
                "Independent trace interrupted");
            await Task.Delay(50);
        }
        Require(peer.WaitForExit(3000), "Independent timer did not finish");
        var warnings = await errors;
        var rows = (await csv).Split('\n',StringSplitOptions.RemoveEmptyEntries).Length - 1;
        Console.WriteLine($"Peer active {first} to {last} ms, checks={observations} rows={rows} loss={loss} exit={peer.ExitCode} after={Query(trace).error}");
        Require(first >= 0 && first < 1500 && last > seconds*1000-500 && peer.ExitCode == 0 && rows > 0 &&
            loss == 0 && Query(trace).error == 4201 &&
            !warnings.Contains("overflow",StringComparison.OrdinalIgnoreCase) &&
            !warnings.Contains("lost",StringComparison.OrdinalIgnoreCase), "Peer trial inconclusive");
    }
}
