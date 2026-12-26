"""Makes the opennow-streamer program trap when it is told to: on the main thread, the commands' and the events'."""
import pathlib, sys

root = pathlib.Path(sys.argv[1])


def change(name, *edits):
    path = root / name
    source = path.read_text(encoding="utf-8")
    for before, added, after in edits:
        assert source.count(before + after) == 1, before + after
        source = source.replace(before + after, before + added + after)
    path.write_text(source, encoding="utf-8")


change("streamer_ffi/program.blood",
       ("", '    assert !(std.sys.Env.var("FAULT_MAIN") is .Some(_))\n', "    let answered = match move spawned {\n"))
change("streamer/streamer.blood",
       ("    let e = engine.Engine.with_media_runtime(move sender, runtime.share())\n",
        '    if std.sys.Env.var("FAULT_EVENTS") is .Some(_) { let _ = faulty.send(std.json.Value.Str("fault")) }\n    faulty.release()\n', ""),
       ("    let sender = engine.EventSender.new(events.sink())\n", "    let faulty = engine.EventSender.new(events.sink())\n", ""),
       ("", '            assert std.json.encode(message) != "\\"fault\\""\n', "            if (try write_message(message)).is_err() { break }\n"),
       ("", '    assert !std.text.contains(std.text.from_utf8_lossy(line), "fault-commands")\n', "    let handled = handle_line(mut e, line)\n"))
