# Events for other systems

Roomwright can tell another system what happens in the room: a hand goes up, a rule
stops a program, a memory module goes missing. This page is for whoever writes the
program that listens.

A teacher switches it on in the console: **Room → Events for other systems…**. They type
the web address of your program, choose what it hears about, and give it the same secret
as the console. **Send a test event** shows whether it works.

## What arrives

Every event is one `POST` with JSON in it. Events come one after the other, in the order
in which they happened.

```json
{
  "id": "evt_5f0c2a7d9b3e41c8a6d2f07b1c94e385",
  "type": "rules.blocked",
  "at": "2026-12-30T10:15:03.120Z",
  "school": "Hill Road School",
  "console": "Ms Okonkwo",
  "pc": {
    "id": "9f3a61c0d27be845",
    "name": "LAB-07",
    "label": "Hugo Silva",
    "group": ["Year 8", "Set 2"],
    "user": "hugo.silva"
  },
  "details": { "kind": "program", "name": "starhopper.exe" }
}
```

| Field | What it is |
|---|---|
| `id` | Different for every event. It stays the same if one is sent again |
| `type` | What has happened, see below |
| `at` | When, in UTC |
| `school`, `console` | From the console's settings |
| `pc` | The PC it is about, or `null`. `name` is the PC's own, `label` is what the desk says, and `user` is whoever is signed in, or `null` |
| `details` | Depends on the type. It is always an object, and often empty |

Fields may be added later, and they can come in any order. Ignore the ones and the types
that you don't know.

## Types

| What the teacher ticks | `type` | `details` |
|---|---|---|
| PCs and who signs in | `pc.connected`, `pc.disconnected` | |
| | `user.signed_in`, `user.signed_out` | `user` |
| Hands and answers | `hand.raised`, `hand.lowered` | |
| | `message.read`, `question.answered` | Not what was written |
| What the rules stop | `rules.blocked` | `kind` (`program`, `site` or `word`) and `name` |
| Missing equipment | `equipment.missing` | `parts`, a list with `kind`, `name`, `serial`, `place`, `last_seen` and `noticed` |
| Recordings | `recording.finished`, `recording.sent` | `of` (the student), `user`, `kind` (`film`, `pictures` or `conversation`), `file`, `began`, `seconds`, `bytes`, `encrypted` |
| Everything done here | `teacher.action` | `teacher`, `target`, `action`, `detail`, `outcome` (`done` or `refused`) and `reason`. The text of messages, questions and “eyes up” is left out |
| Always possible | `test` | Only when somebody presses the button |

`pc.disconnected` also comes when a PC is switched off, and after a moment if the network
fails.

## How to answer

Answer with any status from 200 to 299 as soon as you have the event, and do slow work
afterwards. Then the next one comes.

Anything else means that the event is sent again: after 1 second, 5 seconds, 30 seconds,
2 minutes, 10 minutes, and then every 30 minutes. Up to 5,000 events wait on the teacher's
PC, also while it is switched off. If there are more, the oldest are dropped.

If you answer that the event itself is wrong (400, 409, 411 to 422, or 431), it is tried
three times and then dropped, so that it doesn't block the others.

An event can arrive twice, for example if your answer got lost. Its `id` tells you.

The address has to begin with `https://`, and the teacher's PC has to trust its
certificate. Only on the PC itself, such as `http://127.0.0.1:8080/`, does it work without.
Redirects aren't followed.

## Is it really from the console?

Every request is signed the way [Standard Webhooks](https://www.standardwebhooks.com)
describes. There are ready-made libraries for many languages, and it's little work
without one:

| Header | What it is |
|---|---|
| `webhook-id` | The same as `id` |
| `webhook-timestamp` | When it was sent, in seconds since 1970 |
| `webhook-signature` | `v1,` and then the signature |

The signature is an HMAC with SHA-256 over the id, the timestamp and the body, with full
stops between them. The key is whatever comes after `whsec_` in the secret, decoded from
Base64. Take the body exactly as it arrived.

This is a complete receiver in Python without any extra packages:

```python
import base64, hashlib, hmac, json, os, time
from http.server import BaseHTTPRequestHandler, HTTPServer

KEY = base64.b64decode(os.environ["EVENTS_SECRET"].removeprefix("whsec_"))


def is_real(headers, body):
    sent, stamp = headers["webhook-id"] or "", headers["webhook-timestamp"] or ""
    if not stamp.isdigit() or abs(time.time() - int(stamp)) > 300:
        return False  # Somebody may be playing back an old one.
    text = f"{sent}.{stamp}.".encode() + body
    right = "v1," + base64.b64encode(hmac.digest(KEY, text, hashlib.sha256)).decode()
    given = (headers["webhook-signature"] or "").split()
    return any(hmac.compare_digest(right.encode(), one.encode()) for one in given)


class Events(BaseHTTPRequestHandler):
    def do_POST(self):
        body = self.rfile.read(int(self.headers["Content-Length"] or 0))
        if not is_real(self.headers, body):
            return self.answer(401)
        event = json.loads(body)
        who = (event["pc"] or {}).get("label", "")
        print(event["at"], event["type"], who, event["details"])
        self.answer(204)

    def answer(self, status):
        self.send_response(status)
        self.end_headers()


HTTPServer(("127.0.0.1", 8080), Events).serve_forever()
```

Start it with the secret in `EVENTS_SECRET`, type `http://127.0.0.1:8080/` as the address
in a console on the same PC, and press **Send a test event**. For other PCs, put it behind
a web server that has a certificate.

## Before you use it

Events have the names of students in them. Keep them only as long as you need them, only
where your school is allowed to, and tell students about it.
