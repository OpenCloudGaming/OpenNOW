"""Makes three commands trap: in the call that sends them, in the engine's thread, and in a thread of its own. Also makes
every acquired frame a made-up one, because no CI machine has pictures for all systems; soak.py counts with those.

Usage: add_faults.py COPY_OF_NATIVE_BLOOD"""
import os
import sys

root = sys.argv[1]


def change(file, edit):
    path = os.path.join(root, file)
    changed = edit(open(path, encoding="utf-8").read())
    open(path, "w", encoding="utf-8").write(changed)


def replace(source, old, new):
    assert source.count(old) == 1, old
    return source.replace(old, new)


def insert(after, text):
    global source
    source = replace(source, after, after + text)


path = os.path.join(root, "streamer_ffi/streamer.blood")
source = open(path, encoding="utf-8").read()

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

change("streamer_ffi/calls.blood", lambda text: replace(text, "match move (try s.graphics.acquire_latest()) {", "match move platform.made_up_frame() {"))
# A Windows frame that has no decoder needs nothing of Windows.
change("platform/render_graphics.blood", lambda text: text + """
pub fn made_up_frame() -> Result<GraphicsFrameToken, GraphicsRuntimeError> {
    let ready = std.sync.Channel.new<()>(1)
    let feedback = std.sync.Channel.new<MediaFeedback>(1)
    let frame = WindowsFrame {
        core: D3d11Core.new(MediaStreamConfig.new(), ready.sink()), video: VideoQueue.new(2), feedback: feedback.sink(), mid: "0", selected: .None
        info: GraphicsFrameInfo { width: 64, height: 64, sequence: 1, presentation_time_ns: 1 }
    }
    ready.release()
    feedback.release()
    .Ok(GraphicsFrameToken { owner: 0, epoch: 0, frame: .Windows(move frame), recorded: false })
}
""")
