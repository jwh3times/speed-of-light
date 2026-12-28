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

    static string[] Scenarios(bool failures) =>
        failures ? ["session", "control", "disconnect", "exit"] : ["control"];

    static async Task RequestWindow(string name, int verifier, int target, long birth, string scenario)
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
            if (line == "disconnect" && scenario == "disconnect")
            {
                Require(delivered == 0, "Unexpected early release");
                output.Dispose();
                pipe.Dispose();
                Console.WriteLine("Requester closed its pipe and stays alive for two seconds");
                await Task.Delay(2000);
                return;
            }
            if (line == "alive") { await output.WriteLineAsync("here"); continue; }
            if (line == "broker-gone" && scenario is "timer" or "guard")
            {
                Require(delivered == 0, "Samples released after broker loss");
                Console.WriteLine($"Client {scenario} confirmed broker loss with zero samples");
                return;
            }
            if (line == "discarded" && scenario == "exit")
            {
                Require(delivered == 0, "Unexpected release on target exit");
                Console.WriteLine("Client confirmed zero samples on target exit");
                return;
            }
            Require(scenario == "control", "Unexpected reply in failure round");
            if (line == "end") break;
            Require(line.StartsWith("interval ") && double.TryParse(line.Substring(9),out double ms)
                && double.IsFinite(ms) && ms > 0, "Invalid client sample");
            Console.WriteLine($"Client received {line} ms");
            delivered++;
        }
        Require(delivered > 0, "No intervals delivered");
        await output.WriteLineAsync("received");
    }

    static async Task DesktopVerifier(string serviceName, int target, long birth, string scenario, bool recovery)
    {
        using var self = Process.GetCurrentProcess();
        using var identity = WindowsIdentity.GetCurrent();
        Rights(self, false, "verifier");
        string sid = identity.User!.Value;
        int session = self.SessionId;
        // Only the administrator can write the startup record. The service cannot choose its peer.
        int broker = 0;
        string startup = recovery ? serviceName + scenario : serviceName;
        var timer = Stopwatch.StartNew();
        while (broker == 0 && timer.Elapsed.TotalSeconds < 15)
        {
            await Task.Delay(100);
            try
            {
                foreach (string line in File.ReadAllLines(GuestDir + "status.txt"))
                    if (line.StartsWith($"ready {startup} ")) broker = int.Parse(line.Split(' ')[2]);
            }
            catch (IOException) { }
        }
        Require(broker > 0, "No authenticated service startup");
        using var upstream = new NamedPipeClientStream(".", serviceName + scenario, PipeDirection.InOut,
            PipeOptions.Asynchronous, TokenImpersonationLevel.Identification);
        await upstream.ConnectAsync(5000);
        Require(GetNamedPipeServerProcessId(upstream.SafePipeHandle, out int server) && server == broker,
            "Unexpected service process");
        using var commands = new StreamReader(upstream);
        using var replies = new StreamWriter(upstream) { AutoFlush = true };
        if (scenario == "session")
        {
            Require(await NextLine(commands) == "refused", "Session mismatch accepted");
            // Change only the expected owner or session. Inspect the real target token.
            foreach (var wrong in new[]{"Game owner mismatch", "Game session mismatch"})
            {
                try
                {
                    using var unexpected = CheckGame(target,birth,
                        wrong == "Game owner mismatch" ? "S-1-5-19" : sid,
                        wrong == "Game session mismatch" ? 0 : session,true);
                    throw new InvalidOperationException("Target mismatch accepted");
                }
                catch (InvalidOperationException error) when (error.Message == wrong)
                {
                    Console.WriteLine("Rejected before capture: " + wrong);
                }
            }
            return;
        }
        var clientName = Guid.NewGuid().ToString("N");
        using var pipe = new NamedPipeServerStream(clientName, PipeDirection.InOut, 1, PipeTransmissionMode.Byte,
            PipeOptions.CurrentUserOnly | PipeOptions.Asynchronous);
        using var child = Start(Environment.ProcessPath!,false,"display-request",clientName,self.Id.ToString(),
            target.ToString(),birth.ToString(),scenario);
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
                    var command = await commands.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(12));
                    if (command == null && scenario is "timer" or "guard")
                    {
                        await output.WriteLineAsync("broker-gone");
                        await child.WaitForExitAsync().WaitAsync(TimeSpan.FromSeconds(4));
                        Require(child.ExitCode == 0, "Requester did not withhold data");
                        return;
                    }
                    if (command == null || command.Length > 256) throw new IOException("Missing or invalid command");
                    if (command is "alive" or "disconnect")
                    {
                        string reply;
                        if (!Live(game)) reply = "target-exited";
                        else
                        {
                            Recheck();
                            // Process liveness alone misses a caller that closed its pipe.
                            await output.WriteLineAsync(command);
                            var answer = await input.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(1));
                            if (answer == null && !child.HasExited) reply = "pipe-closed-client-live";
                            else
                            {
                                Require(answer == "here", "Requester lost");
                                Recheck();
                                reply = "yes";
                            }
                        }
                        await replies.WriteLineAsync(reply);
                        if (reply == "yes") continue;
                        Require(await NextLine(commands,10) == "discarded", "Expected discard");
                        if (reply == "target-exited") await output.WriteLineAsync("discarded");
                        await child.WaitForExitAsync().WaitAsync(TimeSpan.FromSeconds(4));
                        Require(child.ExitCode == 0, "Failed requester");
                        return;
                    }
                    Recheck();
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

    static async Task BoundService(string name, string sid, int session, int verifier, string scenario)
    {
        Console.WriteLine($"Round {scenario}");
        using var self = Process.GetCurrentProcess();
        Rights(self,true,"broker");
        var acl = new PipeSecurity();
        acl.AddAccessRule(new PipeAccessRule(new SecurityIdentifier(sid), PipeAccessRights.ReadWrite,AccessControlType.Allow));
        acl.AddAccessRule(new PipeAccessRule(new SecurityIdentifier("S-1-5-19"), PipeAccessRights.FullControl,AccessControlType.Allow));
        using var pipe = NamedPipeServerStreamAcl.Create(name + scenario,PipeDirection.InOut,1,PipeTransmissionMode.Byte,
            PipeOptions.Asynchronous,4096,4096,acl);
        await pipe.WaitForConnectionAsync().WaitAsync(TimeSpan.FromSeconds(12));
        Require(GetNamedPipeClientProcessId(pipe.SafePipeHandle,out int peer) && peer == verifier,
            "Unapproved verifier");
        Require(GetNamedPipeClientSessionId(pipe.SafePipeHandle,out int actual), "Unknown verifier session");
        using var input = new StreamReader(pipe);
        using var output = new StreamWriter(pipe) { AutoFlush = true };
        int expected = scenario == "session" ? 0 : session;
        if (actual != expected)
        {
            Require(scenario == "session" && actual == session, "Unexpected verifier session");
            await output.WriteLineAsync("refused");
            Console.WriteLine("Wrong session refused before capture");
            return;
        }
        Require(scenario != "session", "Missing mismatch");
        Console.WriteLine("Matched startup verifier PID and session on the user-restricted pipe");
        var message = (await NextLine(input,10)).Split(' ');
        Require(message.Length==3 && message[0]=="verified" && long.Parse(message[2])>0, "No verified selection");
        int pid = int.Parse(message[1]);
        Require(pid > 0 && pid != verifier, "Invalid selection");
        async Task<string> Probe(string challenge)
        {
            await output.WriteLineAsync(challenge);
            return await NextLine(input,2);
        }
        async Task Confirm() => Require(await Probe("alive") == "yes", "Lost target verification");
        using var pin = File.Open(ConsolePath,FileMode.Open,FileAccess.Read,FileShare.Read);
        Require(Convert.ToHexString(SHA256.HashData(pin)) == Pin,"Digest mismatch");
        string trace = Name + "." + Guid.NewGuid().ToString("N");
        await Confirm();
        Require(self.SessionId == 0 && ConsolePath == GuestDir + "PresentMon-2.6.1-x64.exe",
            "Only the staged LocalService broker may start a group");
        if (scenario is "timer" or "guard")
        {
            await InterruptBroker(self,name,scenario,pid,Confirm);
            throw new InvalidOperationException("Expected broker exit");
        }
        using var data = new AnonymousPipeServerStream(PipeDirection.In,HandleInheritability.Inheritable);
        using var diagnostics = new AnonymousPipeServerStream(PipeDirection.In,HandleInheritability.Inheritable);
        var command = new System.Text.StringBuilder($"\"{ConsolePath}\" " + string.Join(" ",CaptureArgs(pid,trace,5)));
        uint launch = LaunchGroup(command,data.ClientSafePipeHandle,diagnostics.ClientSafePipeHandle,
            out var handle,out int group);
        using var leader = handle;
        Require(launch == 0 && group > 0 && !leader.IsInvalid, $"Group launch failed {launch}");
        data.DisposeLocalCopyOfClientHandle();
        diagnostics.DisposeLocalCopyOfClientHandle();
        using var pm = Process.GetProcessById(group);
        using var stdout = new StreamReader(data);
        using var stderr = new StreamReader(diagnostics);
        var csv = stdout.ReadToEndAsync();
        var errors = stderr.ReadToEndAsync();
        uint loss = 0;
        int flushes = 0, checks = 0;
        long requested = -1, refused = -1;
        string reason = "";
        var clock = Stopwatch.StartNew();
        string other = Name + ".Peer." + name;
        bool completed = false;
        uint signal = uint.MaxValue;
        try
        {
            Rights(pm,true,"collector");
            while (!pm.HasExited && clock.Elapsed.TotalSeconds < 10)
            {
                if (clock.ElapsedMilliseconds >= checks*250)
                {
                    string challenge = "alive";
                    if ((scenario is "disconnect" or "exit") && requested < 0 &&
                        clock.ElapsedMilliseconds >= 1000 && flushes > 0 && Query(trace).error == 0)
                    {
                        requested = clock.ElapsedMilliseconds;
                        if (scenario == "disconnect") challenge = "disconnect";
                        else Console.WriteLine("Launcher may close its standalone window now");
                    }
                    string result = await Probe(challenge);
                    checks++;
                    if (result != "yes")
                    {
                        refused = clock.ElapsedMilliseconds;
                        reason = result;
                        Console.WriteLine($"Refused {reason} at {refused} ms, trace active={Query(trace).error == 0}");
                        Console.WriteLine($"Peer query before cancellation={Query(other).error}");
                        break;
                    }
                }
                var q = Query(trace);
                if (q.error == 0)
                {
                    loss |= q.events | q.buffers;
                    if (!pm.HasExited && Query(trace,true).error == 0) flushes++;
                }
                else Require(q.error == 4201,"Cannot query trace");
                await Task.Delay(50);
            }
            completed = pm.HasExited && refused < 0;
        }
        finally
        {
            // On refusal or a failed check, ask the pinned group to shut down.
            // If isolation cannot be proven, leave the five-second timer in charge.
            if (!completed && !pm.HasExited)
            {
                signal = BreakGroup(leader,group);
                Console.WriteLine($"Targeted Ctrl+Break result={signal}");
            }
            Require(pm.WaitForExit(8000),"Collector timeout");
            Console.WriteLine($"exit={pm.ExitCode} rechecks={checks} flushes={flushes} loss={loss} after={Query(trace).error}");
            if (refused >= 0)
                Console.WriteLine($"Refusal to collector exit and trace check={clock.ElapsedMilliseconds-refused} ms, peer query after={Query(other).error}");
        }
        var warnings = await errors;
        Require(pm.ExitCode == 0 && flushes>0 && loss==0 && Query(trace).error==4201 &&
            !warnings.Contains("overflow",StringComparison.OrdinalIgnoreCase) &&
            !warnings.Contains("lost",StringComparison.OrdinalIgnoreCase), "Unreliable trace");
        if (scenario is "exit" or "disconnect")
        {
            Require(requested >= 0 && refused >= requested &&
                reason == (scenario == "exit" ? "target-exited" : "pipe-closed-client-live"),
                "Expected failure not observed during capture");
            int rows = (await csv).Split('\n',StringSplitOptions.RemoveEmptyEntries).Length - 1;
            Require(signal == 0 && rows > 0, "Missing cancellation or rows to discard");
            Console.WriteLine($"Discarded {rows} rows, released 0, request to refusal {refused-requested} ms, refusal to cleanup observed {clock.ElapsedMilliseconds-refused} ms");
            await output.WriteLineAsync("discarded");
            return;
        }
        Require(refused < 0, "Lost control during capture");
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
