"""Makes three commands trap: in the call that sends them, in the engine's thread, and in a thread of its own."""
import sys

path = sys.argv[1]
source = open(path, encoding="utf-8").read()


def insert(after, text):
    global source
    assert source.count(after) == 1, after
    source = source.replace(after, after + text)


insert("    if s.has_failed() { return .Panic }\n", """    if std.text.contains(std.text.from_utf8_lossy(bytes), "fault-call") { assert false }
""")
insert("            .Ok(command) => {\n", """                if command.kind == "fault-engine" { assert false }
                if command.kind == "fault-thread" { fault_elsewhere() }
""")
source += """
priv fn fault_elsewhere() needs { Host } {
    let spawned = std.sys.Thread.spawn<bool, ()>(false, std.sys.Thread.Options { name: .Some("faulty") }) { move fine => assert fine }
    match move spawned {
        .Ok(thread) => std.sys.Thread.join(move thread)
        .Err(e) => { let std.sys.Thread.SpawnError { .. } = move e }
    }
}
"""
open(path, "w", encoding="utf-8").write(source)
