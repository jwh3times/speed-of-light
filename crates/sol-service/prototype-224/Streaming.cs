// Disposable #224. A live queue belongs to exactly one viewer subscription.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.IO.Pipes;
using System.Linq;
using System.Security.Cryptography;
using System.Text;
using System.Threading.Tasks;
using Microsoft.Win32.SafeHandles;

static partial class Trial
{
    const int LiveBatches = 8;

    sealed class StreamQueue
    {
        readonly List<string> waiting = new();
        bool retired;
        int read, sent, queued, late, batches;
        public double Cut { get; private set; }
        public long Due { get; private set; }

        public void Add(string cpu, string duration)
        {
            lock (waiting)
            {
                read++;
                if (retired) { late++; return; }
                Require(waiting.Count < 64,"Delivery queue overflow");
                waiting.Add(cpu + "/" + duration);
            }
        }

        public bool Ready(long elapsed)
        {
            lock (waiting) return !retired && elapsed >= Due && waiting.Count >= 3;
        }

        // A fresh positive check is required before any batch can leave the queue.
        // Only the controller calls this method. The CSV reader can add rows concurrently.
        string[] Release(bool allowed)
        {
            lock (waiting)
            {
                if (retired) return [];
                if (!allowed)
                {
                    retired = true;
                    Cut = Stopwatch.GetTimestamp() * 1000.0 / Stopwatch.Frequency;
                    queued = waiting.Count;
                    waiting.Clear();
                    return [];
                }
                var result = waiting.ToArray();
                waiting.Clear();
                return result;
            }
        }

        public async Task<bool> Dispatch(NamedPipeServerStream pipe, StreamReader input, Stopwatch active)
        {
            await pipe.WriteAsync("alive?\n"u8.ToArray());
            string? reply = await input.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(2));
            var next = Release(reply == "yes");
            if (next.Length == 0)
            {
                Console.WriteLine($"Revoked on {reply ?? "pipe EOF"} batches={batches} sent={sent} queued={queued}");
                Require(batches == LiveBatches && queued > 0 && reply is null or "exited","Unexpected withdrawal");
                return false;
            }
            string message = $"frames {batches+1} {string.Join(" ",next)}\n";
            await pipe.WriteAsync(Encoding.UTF8.GetBytes(message));
            Require(await NextLine(input,2) == $"received {batches+1} {next.Length}","Missing receipt");
            sent += next.Length;
            batches++;
            Require(batches <= LiveBatches,"Extra batch");
            Console.WriteLine($"Batch {batches} delivered={next.Length} at={active.ElapsedMilliseconds} ms");
            Due = active.ElapsedMilliseconds + 250;
            return true;
        }

        public void Report()
        {
            // Even a delayed positive reply cannot release old data.
            Require(retired && Release(true).Length == 0 && waiting.Count == 0 &&
                sent > 0 && read == sent + queued + late,"Incomplete stream accounting");
            Console.WriteLine($"Stream read={read} acknowledged={sent} discarded={queued} later drain={late} outstanding={waiting.Count}");
        }
    }

    static async Task ReceiveStream(NamedPipeClientStream pipe, StreamReader input, bool first,
        int target, SafeProcessHandle game, double selected)
    {
        double last = selected;
        int received = 0;
        for (int i=1; ; ++i)
        {
            Require(await NextLine(input,7) == "alive?" && Live(game),"Unexpected delivery or target loss");
            if (i > LiveBatches) break;
            await pipe.WriteAsync("yes\n"u8.ToArray());
            var line = await input.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(2));
            Require(line != null && line.Length <= 4096 && Live(game),"Missing or invalid stream");
            var fields = line!.Split(' ');
            Require(fields.Length >= 5 && fields[0] == "frames" && fields[1] == i.ToString(),"Wrong batch");
            foreach (var field in fields.Skip(2))
            {
                var pair = field.Split('/');
                Require(pair.Length == 2,"Invalid interval");
                double cpu = double.Parse(pair[0]), duration = double.Parse(pair[1]);
                Require(double.IsFinite(cpu) && cpu > last && double.IsFinite(duration) && duration > 0,
                    "Stale, repeated or invalid interval");
                last = cpu;
                received++;
            }
            await pipe.WriteAsync(Encoding.UTF8.GetBytes($"received {i} {fields.Length-2}\n"));
        }

        Console.WriteLine($"Viewer first={first} received={received} in {LiveBatches} batches");
        if (first) return; // Dispose this data pipe while keeping the independent registration open.

        // Only the dedicated test binary may receive a normal window close request.
        var path = new StringBuilder(32768);
        int size = path.Capacity;
        Require(QueryFullProcessImageNameW(game,0,path,ref size) &&
            Path.GetFileName(path.ToString()) == "Sol224Window.exe","Not the trial window");
        using var file = File.Open(path.ToString(),FileMode.Open,FileAccess.Read,FileShare.Read);
        Require(Convert.ToHexString(SHA256.HashData(file)) ==
            "8FD216F9BBF2BB3D8CFC0B358D8F87B166D1387C92299961ED7376366C080654","Unexpected renderer build");
        using var window = Process.GetProcessById(target);
        Require(Live(game) && window.MainWindowTitle == "Trial 224" && window.CloseMainWindow(),"Window did not close");
        var timer = Stopwatch.StartNew();
        while (Live(game) && timer.ElapsedMilliseconds < 1500) await Task.Delay(10);
        Require(!Live(game),"Expected confirmed renderer exit");
        await pipe.WriteAsync("exited\n"u8.ToArray());
        Require(await NextLine(input,8) == "complete" &&
            await input.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(2)) == null,"Late frame after target exit");
        Console.WriteLine("Viewer observed target exit, completion and EOF without a late batch");
    }
}
