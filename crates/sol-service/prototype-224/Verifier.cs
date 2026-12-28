// Throwaway #224. Trusted one-shot startup binds a desktop verifier to a collector.
// Only the verifier can request a trace. Its child client inherits the same filtered token.
using System;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.IO.Pipes;
using System.Linq;
using System.Security.AccessControl;
using System.Security.Cryptography;
using System.Security.Principal;
using System.Threading.Tasks;

static partial class Trial
{
    static async Task<string> NextLine(StreamReader input, int seconds = 4)
    {
        var line = await input.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(seconds));
        Require(line != null && line.Length <= 256, "Missing or invalid trial message");
        return line!;
    }

    static async Task RequestWindow(string name, int verifier, int target, long birth)
    {
        using var self = Process.GetCurrentProcess();
        Rights(self, false, "requester");
        Denied();
        using var pipe = new NamedPipeClientStream(".", name, PipeDirection.InOut,
            PipeOptions.Asynchronous | PipeOptions.CurrentUserOnly, TokenImpersonationLevel.Identification);
        await pipe.ConnectAsync(5000);
        Require(GetNamedPipeServerProcessId(pipe.SafePipeHandle, out int peer) && peer == verifier,
            "Wrong verifier");
        using var input = new StreamReader(pipe);
        using var output = new StreamWriter(pipe) { AutoFlush = true };
        foreach (var candidate in new[]{"0 0", $"{target} {birth-1}", $"{self.Id} {Birth(self)}"})
        {
            await output.WriteLineAsync(candidate);
            Require(await NextLine(input) == "refused", "Bad target accepted");
        }
        Console.WriteLine("Client confirmed rejection of zero PID, stale creation time and wrong image");
        await output.WriteLineAsync($"{target} {birth}");
        int delivered = 0;
        while (true)
        {
            var line = await NextLine(input, 15);
            if (line == "end") break;
            Require(line.StartsWith("interval ") && double.TryParse(line.Substring(9),out double ms)
                && double.IsFinite(ms) && ms > 0, "Invalid client sample");
            Console.WriteLine($"Client received {line} ms");
            delivered++;
        }
        Require(delivered > 0, "No intervals delivered");
        await output.WriteLineAsync("received");
    }

    static async Task DesktopVerifier(string serviceName, int target, long birth)
    {
        using var self = Process.GetCurrentProcess();
        using var identity = WindowsIdentity.GetCurrent();
        Rights(self, false, "verifier");
        string sid = identity.User!.Value;
        int session = self.SessionId;
        // Only the administrator can write the startup record. The service cannot choose its peer.
        int broker = 0;
        var timer = Stopwatch.StartNew();
        while (broker == 0 && timer.Elapsed.TotalSeconds < 15)
        {
            await Task.Delay(100);
            try
            {
                foreach (string line in File.ReadAllLines(GuestDir + "status.txt"))
                    if (line.StartsWith($"ready {serviceName} ")) broker = int.Parse(line.Split(' ')[2]);
            }
            catch (IOException) { }
        }
        Require(broker > 0, "No authenticated service startup");
        using var upstream = new NamedPipeClientStream(".", serviceName, PipeDirection.InOut,
            PipeOptions.Asynchronous, TokenImpersonationLevel.Identification);
        await upstream.ConnectAsync(5000);
        Require(GetNamedPipeServerProcessId(upstream.SafePipeHandle, out int server) && server == broker,
            "Unexpected service process");
        using var commands = new StreamReader(upstream);
        using var replies = new StreamWriter(upstream) { AutoFlush = true };
        var clientName = Guid.NewGuid().ToString("N");
        using var pipe = new NamedPipeServerStream(clientName, PipeDirection.InOut, 1, PipeTransmissionMode.Byte,
            PipeOptions.CurrentUserOnly | PipeOptions.Asynchronous);
        using var child = Start(Environment.ProcessPath!,false,"display-request",clientName,self.Id.ToString(),
            target.ToString(),birth.ToString());
        await pipe.WaitForConnectionAsync().WaitAsync(TimeSpan.FromSeconds(6));
        Require(!child.HasExited && GetNamedPipeClientProcessId(pipe.SafePipeHandle,out int client)
            && client == child.Id && GetNamedPipeClientSessionId(pipe.SafePipeHandle,out int actual)
            && session == actual, "Unexpected desktop client");
        using var input = new StreamReader(pipe);
        using var output = new StreamWriter(pipe) { AutoFlush = true };
        for (int attempt = 0; attempt < 4; attempt++)
        {
            var request = (await NextLine(input)).Split(' ');
            Require(request.Length == 2, "Invalid selector");
            int pid = int.Parse(request[0]);
            long created = long.Parse(request[1]);
            Microsoft.Win32.SafeHandles.SafeProcessHandle game;
            try { game = CheckGame(pid,created,sid,session,true); }
            catch (Exception ex) when (ex is Win32Exception or InvalidOperationException)
            {
                Console.WriteLine("Rejected before capture: " + ex.Message);
                await output.WriteLineAsync("refused");
                continue;
            }
            using (game)
            {
                // Pass only the verified instance to the broker. Pin it until the last reply.
                void Recheck()
                {
                    Require(!child.HasExited && Live(game), "Client or target exited");
                    using var current = CheckGame(pid,created,sid,session,true,quiet:true);
                }
                Recheck();
                await replies.WriteLineAsync($"verified {pid} {created}");
                while (true)
                {
                    string command = await NextLine(commands, 12);
                    Recheck();
                    if (command == "alive") { await replies.WriteLineAsync("yes"); continue; }
                    if (command == "end")
                    {
                        await output.WriteLineAsync("end");
                        Require(await NextLine(input) == "received", "No client receipt");
                        await replies.WriteLineAsync("received");
                        await child.WaitForExitAsync().WaitAsync(TimeSpan.FromSeconds(4));
                        Require(child.ExitCode == 0, "Client failed");
                        return;
                    }
                    Require(command.StartsWith("interval "), "Unexpected service message");
                    await output.WriteLineAsync(command);
                }
            }
        }
        throw new IOException("No verified target");
    }

    static async Task BoundService(string name, string sid, int session, int verifier)
    {
        using var self = Process.GetCurrentProcess();
        Rights(self,true,"broker");
        var acl = new PipeSecurity();
        acl.AddAccessRule(new PipeAccessRule(new SecurityIdentifier(sid), PipeAccessRights.ReadWrite,AccessControlType.Allow));
        acl.AddAccessRule(new PipeAccessRule(new SecurityIdentifier("S-1-5-19"), PipeAccessRights.FullControl,AccessControlType.Allow));
        using var pipe = NamedPipeServerStreamAcl.Create(name,PipeDirection.InOut,1,PipeTransmissionMode.Byte,
            PipeOptions.Asynchronous,4096,4096,acl);
        await pipe.WaitForConnectionAsync().WaitAsync(TimeSpan.FromSeconds(12));
        Require(GetNamedPipeClientProcessId(pipe.SafePipeHandle,out int peer) && peer == verifier &&
            GetNamedPipeClientSessionId(pipe.SafePipeHandle,out int actual) && actual == session,
            "Unapproved verifier");
        Console.WriteLine("Matched startup verifier PID and session on the user-restricted pipe");
        using var input = new StreamReader(pipe);
        using var output = new StreamWriter(pipe) { AutoFlush = true };
        var message = (await NextLine(input,10)).Split(' ');
        Require(message.Length==3 && message[0]=="verified" && long.Parse(message[2])>0, "No verified selection");
        int pid = int.Parse(message[1]);
        Require(pid > 0 && pid != verifier, "Invalid selection");
        async Task Confirm()
        {
            await output.WriteLineAsync("alive");
            Require(await NextLine(input,2) == "yes", "Lost target verification");
        }
        using var pin = File.Open(ConsolePath,FileMode.Open,FileAccess.Read,FileShare.Read);
        Require(Convert.ToHexString(SHA256.HashData(pin)) == Pin,"Digest mismatch");
        string trace = Name + "." + Guid.NewGuid().ToString("N");
        await Confirm();
        using var pm = Collect(pid,trace,5);
        var csv = pm.StandardOutput.ReadToEndAsync();
        var errors = pm.StandardError.ReadToEndAsync();
        uint loss = 0;
        int flushes = 0, checks = 0;
        var clock = Stopwatch.StartNew();
        try
        {
            Rights(pm,true,"collector");
            while (!pm.HasExited && clock.Elapsed.TotalSeconds < 10)
            {
                if (clock.ElapsedMilliseconds >= checks*250) { await Confirm(); checks++; }
                var q = Query(trace);
                if (q.error == 0)
                {
                    loss |= q.events | q.buffers;
                    if (!pm.HasExited && Query(trace,true).error == 0) flushes++;
                }
                else Require(q.error == 4201,"Cannot query trace");
                await Task.Delay(50);
            }
        }
        finally
        {
            // On a broken connection, discard all rows and drain the bounded trace.
            Require(pm.WaitForExit(8000),"Collector timeout");
            Console.WriteLine($"exit={pm.ExitCode} rechecks={checks} flushes={flushes} loss={loss} after={Query(trace).error}");
        }
        var warnings = await errors;
        Require(pm.ExitCode == 0 && flushes>0 && loss==0 && Query(trace).error==4201 &&
            !warnings.Contains("overflow",StringComparison.OrdinalIgnoreCase) &&
            !warnings.Contains("lost",StringComparison.OrdinalIgnoreCase), "Unreliable trace");
        await Confirm();
        var lines = (await csv).Split('\n',StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);
        Require(lines.Length>1, "No collector rows");
        var columns = lines[0].Split(',');
        int id=Array.IndexOf(columns,"ProcessID"), display=Array.IndexOf(columns,"DisplayedTime");
        int swap=Array.IndexOf(columns,"SwapChainAddress");
        Require(id>=0 && display>=0 && swap>=0, "Missing columns");
        string? surface = null;
        int drops = 0;
        var samples = new System.Collections.Generic.List<double>();
        foreach (var line in lines.Skip(1))
        {
            var row = line.Split(',');
            Require(row.Length==columns.Length && row[id]==pid.ToString(),"Unexpected process");
            surface ??= row[swap];
            Require(surface == row[swap],"Ambiguous standalone swap chain");
            if (row[display]=="NA") { drops++; continue; }
            double duration = double.Parse(row[display]);
            Require(double.IsFinite(duration) && duration>0,"Invalid interval");
            samples.Add(duration);
        }
        Require(samples.Count>0, "No display evidence");
        Console.WriteLine($"Standalone displayed={samples.Count} undisplayed={drops} oneSurface=yes");
        await Confirm();
        foreach (var ms in samples.Take(3)) await output.WriteLineAsync($"interval {ms}");
        await output.WriteLineAsync("end");
        Require(await NextLine(input)=="received","Missing delivery receipt");
        Console.WriteLine("Client confirmed receipt. ETW trial complete");
    }
}
