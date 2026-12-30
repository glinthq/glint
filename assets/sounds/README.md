# Glint's sounds

Two short sounds for agent chats, made for Glint by [`make.py`](make.py), which synthesizes them: no
recording or sample is in them. Tune its parameters and rebuild; don't edit the outputs by hand.

| File | When it plays | Length |
| --- | --- | --- |
| `needs-you.ogg` | A chat starts to wait for the person: a permission, a question. A rising two-note chime. | 0.42 s |
| `done.ogg` | A chat's turn ends, finished or stopped with an error. One note that settles down. | 0.38 s |

Both are mono Ogg Vorbis at 48 kHz, peaking at -10 dBFS. The app embeds them
(`crates/glint-app/src/attention.rs`), and `glint.agents.sound` says when they play.
