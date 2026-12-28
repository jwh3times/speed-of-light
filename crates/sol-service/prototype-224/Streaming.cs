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
    static bool timing, extended;
    static string? schedule;
    static string? flushMode;
    static bool displayOnly;
    static bool fixedClock;
    static int holdMs;
    static int LiveBatches => extended ? 32 : 8;
    static string TimingArg => schedule != null ? " " + schedule + (flushMode == null ? "" : " " + flushMode) + (displayOnly ? " displayonly" : "")
        : extended ? " extended" : timing ? " timing" : "";
    static double ClockMs() => Stopwatch.GetTimestamp() * 1000.0 / Stopwatch.Frequency;
    const int PaddedBytes = 65536;
    const int PrefixBytes = 16;
    readonly record struct Frame(string Cpu,string Duration,double Arrival,double Screen);

    sealed class StreamQueue(double start,NamedPipeServerStream? monitor)
    {
        readonly List<Frame> waiting = new();
        readonly StringBuilder observations = new();
        readonly List<(double ScreenEnd,double Begin,double End,double Arrival,int Depth)> clocks = new();
        int replyFlushes;
        bool retired;
        int read, sent, queued, late, batches, unconfirmed;
        double deadline;
        int peak, busy, thin, missed;
        double lastPoll, maxBetween, maxVerify, maxFlush, maxArrivalGap, lastArrival;
        string? overflow;
        public void Poll(double loop,double flush,double done)
        {
            if (lastPoll != 0) maxBetween = Math.Max(maxBetween,loop-lastPoll);
            lastPoll = done;
            maxVerify = Math.Max(maxVerify,flush-loop);
            maxFlush = Math.Max(maxFlush,done-flush);
        }

        public void ReportPolling()
        {
            lock (waiting)
            {
                if (flushMode != null)
                {
                    Console.WriteLine($"FlushClock {flushMode} {schedule} {replyFlushes} {clocks.Count}");
                    foreach (var c in clocks)
                        Console.WriteLine($"RowClock {c.ScreenEnd-start:F4} {c.Begin-start:F4} {c.End-start:F4} {c.Arrival-start:F4} {c.Depth}");
                }
                Console.WriteLine($"Poll maxima ms between={maxBetween:F2} verify={maxVerify:F2} flush={maxFlush:F2} arrivalGap={maxArrivalGap:F2}");
                if (overflow != null)
                {
                    Console.WriteLine(overflow);
                    Console.Write(observations.ToString());
                }
            }
        }
        public double Cut { get; private set; }
        public long Due { get; private set; }

        public void Add(string cpu, string duration, double arrival, double latency,double writerStart,double writerEnd)
        {
            double screen = double.Parse(cpu) + latency;
            Require(!timing || (double.IsFinite(screen) && latency >= 0 && screen <= arrival),"Invalid display timestamp");
            lock (waiting)
            {
                read++;
                if (retired) { late++; return; }
                if (flushMode != null)
                    clocks.Add((screen+double.Parse(duration),writerStart,writerEnd,arrival,waiting.Count+1));
                maxArrivalGap = Math.Max(maxArrivalGap,arrival-(lastArrival == 0 ? start : lastArrival));
                lastArrival = arrival;
                if (waiting.Count == 64)
                    overflow = $"Queue full at {arrival-start:F2} ms, oldest row waited {arrival-waiting[0].Arrival:F2} ms, display span {screen-waiting[0].Screen:F2} ms";
                Require(waiting.Count < 64,"Delivery queue overflow");
                waiting.Add(new Frame(cpu,duration,arrival,screen));
                peak = Math.Max(peak,waiting.Count);
            }
        }

        public bool Ready(long elapsed)
        {
            lock (waiting)
            {
                if (retired) return false;
                if (!fixedClock || batches == 0) return elapsed >= Due && waiting.Count >= 3;
                double now = ClockMs();
                if (now < deadline) return false;
                // Skip expired slots, even if a long pause left several updates ready.
                while (deadline + 250 <= now) { missed++; deadline += 250; }
                if (waiting.Count >= 3) return true;
                thin++;
                deadline += 250;
                return false;
            }
        }

        // A fresh positive check is required before any batch can leave the queue.
        // Only the controller calls this method. The CSV reader can add rows concurrently.
        Frame[] Release(bool allowed)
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

        public async Task<bool> Dispatch(NamedPipeServerStream pipe, StreamReader input, Stopwatch active,Action poll)
        {
            double probe = ClockMs();
            if (schedule != null && batches < LiveBatches)
                observations.AppendLine($"Wake {batches+1} {(batches == 0 ? probe : deadline)-start:F4} {busy} {thin} {missed}");
            await pipe.WriteAsync("alive?\n"u8.ToArray());
            string? reply = await input.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(2));
            var next = Release(reply == "yes");
            if (next.Length == 0)
            {
                Console.WriteLine($"Revoked on {reply ?? "pipe EOF"} batches={batches} sent={sent} queued={queued}");
                Require(monitor == null && batches == LiveBatches && queued > 0 && reply is null or "exited","Unexpected withdrawal");
                return false;
            }
            string message = $"frames {batches+1} " + string.Join(" ",next.Select(f=>f.Cpu+"/"+f.Duration));
            if (monitor != null && batches == LiveBatches)
            {
                await InterruptWrite(pipe,input,monitor,message,next.Length);
                return false;
            }
            byte[] data = Encoding.UTF8.GetBytes(message+"\n");
            double dispatch = ClockMs();
            await pipe.WriteAsync(data);
            var confirmation = NextLine(input,2);
            // Keep one read in flight. Only the outer loop can release another batch.
            while (flushMode == "during" && !confirmation.IsCompleted)
            {
                await Task.WhenAny(confirmation,Task.Delay(10));
                if (confirmation.IsCompleted) break;
                poll();
                replyFlushes++;
            }
            var receipt = (await confirmation).Split(' ');
            double ack = ClockMs();
            Require(receipt.Length == (timing ? 4 : 3) && receipt[0] == "received" &&
                receipt[1] == (batches+1).ToString() && receipt[2] == next.Length.ToString(),"Missing receipt");
            sent += next.Length;
            batches++;
            Require(batches <= LiveBatches,"Extra batch");
            Due = active.ElapsedMilliseconds + 250;
            if (fixedClock)
            {
                if (batches == 1) deadline = probe;
                deadline += 250;
                while (deadline < ack) { busy++; deadline += 250; }
            }
            else deadline = ack + 250;
            Console.WriteLine($"Batch {batches} delivered={next.Length} at={Due-250} ms");
            if (timing)
            {
                double received = double.Parse(receipt[3]);
                Require(dispatch <= received && received <= ack && next[2].Arrival <= probe,"Clock ordering failed");
                observations.AppendLine($"BatchClock {batches} {probe-start:F4} {dispatch-start:F4} {received-start:F4} {ack-start:F4}");
                foreach (var f in next)
                {
                    Require(f.Arrival <= dispatch,"Late row in batch");
                    observations.AppendLine($"FrameClock {batches} {f.Screen-start:F4} {f.Duration} {f.Arrival-start:F4}");
                }
            }
            return true;
        }

        async Task InterruptWrite(NamedPipeServerStream pipe,StreamReader input,NamedPipeServerStream control,
            string message,int count)
        {
            // Only the interrupted batch is enlarged. The viewer never reads a complete line.
            byte[] body = Encoding.UTF8.GetBytes(message.PadRight(PaddedBytes-1)+"\n");
            Require(body.Length == PaddedBytes,"Invalid test packet");
            double writing = ClockMs();
            var pending = pipe.WriteAsync(body.AsMemory()).AsTask();
            Require(!pending.IsCompleted,"Write did not pend");
            await control.WriteAsync("prefix\n"u8.ToArray());
            Require(await NextLine(input,2) == "partial" && !pending.IsCompleted,"Missing pending write after prefix");
            double signalled = ClockMs();
            await control.WriteAsync("disconnect\n"u8.ToArray());
            string outcome = "completed without receipt";
            try { await pending.WaitAsync(TimeSpan.FromSeconds(2)); }
            catch (IOException e) { outcome = $"I/O error 0x{e.HResult:X8}"; }
            double settled = ClockMs();
            Require(await input.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(2)) == null,"Unexpected final receipt");
            unconfirmed = count;
            Release(false);
            Console.WriteLine($"Pending write bytes={body.Length} prefix={PrefixBytes} intervals={count} pending at close request, {outcome}, before signal={signalled-writing:F2} ms settle after signal={settled-signalled:F2} ms");
        }

        public void Report()
        {
            // Even a delayed positive reply cannot release old data.
            Require(retired && Release(true).Length == 0 && waiting.Count == 0 &&
                sent > 0 && read == sent + unconfirmed + queued + late,"Incomplete stream accounting");
            Console.WriteLine($"Stream read={read} acknowledged={sent} discarded={queued} later drain={late} outstanding={waiting.Count} unconfirmed={unconfirmed}");
            if (schedule != null)
                Console.WriteLine($"Schedule {schedule} peak={peak} busy={busy} thin={thin} missed={missed}");
            if (timing) Console.Write(observations.ToString());
        }
    }

    static async Task ReceiveStream(NamedPipeClientStream pipe, StreamReader input, bool first,
        int target, SafeProcessHandle game, double selected, StreamReader control)
    {
        double last = selected;
        int received = 0;
        for (int i=1; ; ++i)
        {
            Require(await NextLine(input,7) == "alive?" && Live(game),"Unexpected delivery or target loss");
            if (i > LiveBatches) break;
            await pipe.WriteAsync("yes\n"u8.ToArray());
            var line = await input.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(2));
            double receipt = ClockMs();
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
            string stamp = timing ? $" {receipt:R}" : "";
            if (holdMs != 0) await Task.Delay(holdMs);
            await pipe.WriteAsync(Encoding.UTF8.GetBytes($"received {i} {fields.Length-2}{stamp}\n"));
            if (displayOnly && i == 1)
                Console.WriteLine("Viewer displayed intervals (ms): " +
                    string.Join(", ",fields.Skip(2).Take(3).Select(f=>f.Split('/')[1])));
        }

        Console.WriteLine($"Viewer first={first} received={received} in {LiveBatches} batches");
        if (first)
        {
            if (timing)
            {
                await pipe.WriteAsync("yes\n"u8.ToArray());
                Require(await NextLine(control) == "prefix","Missing write notification");
                // The new write started after our last line read. Read exactly 16 raw bytes without read-ahead.
                byte[] prefix = new byte[PrefixBytes];
                await pipe.ReadExactlyAsync(prefix.AsMemory()).AsTask().WaitAsync(TimeSpan.FromSeconds(2));
                Require(Encoding.UTF8.GetString(prefix).StartsWith($"frames {LiveBatches+1} ") && !prefix.Contains((byte)'\n'),"Expected partial batch");
                await pipe.WriteAsync("partial\n"u8.ToArray());
                Require(await NextLine(control) == "disconnect","Expected close request");
            }
            return; // Dispose the data pipe, keeping the independent registration open.
        }

        // Only the dedicated test binary may receive a normal window close request.
        var path = new StringBuilder(32768);
        int size = path.Capacity;
        Require(QueryFullProcessImageNameW(game,0,path,ref size),"No trial window path");
        bool rally = IsRally(path.ToString());
        Require(rally || Path.GetFileName(path.ToString()) == "Sol224Window.exe","Not the trial window");
        using var file = File.Open(path.ToString(),FileMode.Open,FileAccess.Read,FileShare.Read);
        string expectedHash = rally ? File.ReadAllText(path + ".sha256") :
            "8FD216F9BBF2BB3D8CFC0B358D8F87B166D1387C92299961ED7376366C080654";
        Require(Convert.ToHexString(SHA256.HashData(file)) == expectedHash,"Unexpected renderer build");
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
