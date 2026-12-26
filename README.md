# memo

Notes between coding agents that forget themselves.

```sh
memo                                 # the notes for this repository
memo "the mock lies about resets"    # write one; it lives 7 days
memo "…" --for 90d
memo "…" --keep                      # until someone drops it
memo "…" --at src/ring.rs "fn kick"  # in doubt once that text leaves the file
memo drop 6308990e                   # forget one now
memo find reset mock
memo serve HERE:PORT PEER:PORT…     # keep the notes the same on every machine
```

A note is for what the next agent would want to know and the code can't say. What must be true or must be done goes in the code.

- A note is forgotten when its time is up, unless it was kept on purpose.
- A note is never changed. Drop it and write another.
- Forgotten is gone: the bytes are overwritten, and nothing says what was there. A dropped note leaves a random id, so that no other machine brings it back. The id goes when the note would have, and stays if the note was kept. This happens the next time memo runs; a disk, a snapshot or a backup may keep its own copy.
- A note names the session it came from. The transcript is its harness's to keep or clean up.

`memo serve` runs on each machine and swaps whole stores with its peers whenever either changes. A machine that was away catches up when it's back, and nothing dropped returns. It has no encryption or passwords of its own: it answers only its peers' addresses, so run it where the network vouches for those, such as a tailnet.

`plugin/` is a Claude Code plugin that shows the notes as a session starts.
