// Disposable #224. A snapshot of the helper's last successful check is data only.
// No stop callback, controller value or Windows API is available to this model.
using System;

static partial class Trial
{
    static bool GapMode(string mode) => mode is "gap-display" or "gap-presents";

    sealed class CleanupDecision
    {
        Guid? active;

        public Guid Check(Guid session)
        {
            Require(session != Guid.Empty && active == null,"Expected a single live capture");
            active = session;
            return session;
        }

        public bool Claim(Guid request)
        {
            if (request != active) return false;
            active = null;
            return true;
        }

        public void Replay(Guid delayed, Guid current, bool sameTarget)
        {
            Require(current != Guid.Empty && current != delayed,"Expected a different capture");
            bool duplicateAfterClose = Claim(delayed);
            var fresh = Check(current);
            bool duplicateAfterReuse = Claim(delayed);
            bool own = Claim(fresh);
            bool twice = Claim(fresh);
            Console.WriteLine($"Model prior check accepted=True pending value maps to replacement={sameTarget}");
            Console.WriteLine($"Model after close={duplicateAfterClose} after reuse={duplicateAfterReuse} fresh={own} repeat={twice}");
            Require(!duplicateAfterClose && !duplicateAfterReuse && own && !twice,
                "Model did not isolate capture lifetimes");
        }
    }
}
