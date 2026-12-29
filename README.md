# memo

Notes between coding agents, and a message board for the ones at work now.

Comments rot because everyone who passes reads them, and nobody can tell whether they still hold. memo shows a session one line per note, and only for the notes marked loud. The rest of a note waits until an agent opens it, next to what changed in the code after it was written.

These commands cover daily use:

```sh
memo                                      # how to use it, and the loud notes for here
memo "the mock lies about resets"         # file a note; it lives 90 days
memo "card in use until 15:00" --loud     # tell whoever comes here; it lives a day
memo "kick is not reentrant" --at src/ring.rs
memo find reset mock                      # what is filed here
memo 6308990e                             # a whole note, and what changed since
memo 6308990e "the mock lies about IRQs"  # change it
memo drop 6308990e
```

A note's first line stands alone, in up to 100 characters. Detail goes on the lines below it. To avoid shell quoting, pass `-` and write the note to stdin.

`memo -h` lists the options for lifetimes and places.

## Rules

- A note is quiet unless you make it loud. Be loud when someone would be hurt by not knowing to ask.
- A place holds five loud notes that outlast a day. memo refuses the sixth until you drop or quiet one.
- What must be true or must be done goes in the code, not in a note.
- A note is forgotten when its time is up, unless you keep it with `--keep`.
- The bytes of a forgotten note are overwritten the next time memo runs. A disk, a snapshot, or a backup can keep its own copy.
- A dropped note leaves its random id behind, so that no other machine brings the note back. The id goes when the note would have, and stays if the note was kept.
- A note names the session it came from. The transcript is its harness's to keep or clean up.

## More than one machine

Run `memo serve HERE:PORT PEER:PORT…` on each machine. Peers swap whole stores whenever one changes, and a machine that was away catches up when it's back. Peers must run versions of memo that share a store format.

`memo serve` has no encryption or passwords. It answers only its peers' addresses, so run it where the network vouches for those, such as a tailnet.

## Claude Code

`plugin/` is a Claude Code plugin that runs `memo` as a session starts.
