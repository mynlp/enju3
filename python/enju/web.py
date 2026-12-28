"""A web page to parse sentences interactively and see the results: the
phrase structure tree, the signs of its phrases and words (as attribute-value
matrices), the predicate-argument relations, and the outputs.

    enju serve --model ... [--grammar ...] [--port 8000]

then open http://localhost:8000/.  The page (web/index.html) posts the text
to /parse and draws the JSON it gets back.  Requests are handled one at a
time (the parser is not shared between threads).
"""

import json
import os
import sys
import time
import traceback
import xml.etree.ElementTree as ET
from http.server import BaseHTTPRequestHandler, HTTPServer
from importlib.resources import files
from urllib.parse import urlsplit

import enju_parser

from .pipeline import ByteOffsets, EnjuPipeline, EnjuResult, freeze_loaded
from .preprocess import clean, line_sentences, lines, sentences, word_sentences

# The body of a request at most, in bytes.
MAX_BODY = 1 << 20
# The n-best parses of a sentence at most.
MAX_NBEST = 20
# The parses of one request at most (sentences x n-best; the response, with
# the signs, is kept in memory).
MAX_PARSES = 200
# Seconds to parse the sentences of a request at most (the later sentences
# are left out): a request does not hold up the others for long.
PARSE_TIME = 60
MODES = ("text", "lines", "tokenized")


class BadRequest(Exception):
    """A request that cannot be handled: its status and message."""

    def __init__(self, code: int, message: str):
        super().__init__(message)
        self.code = code


def read_request(headers, rfile) -> dict:
    """The JSON object of a request to /parse, checked: {"text": str, "mode":
    one of MODES, "nbest": 1..MAX_NBEST, "signs": bool}."""
    length = headers.get("Content-Length")
    if length is None:
        raise BadRequest(411, "no Content-Length")
    length = length.strip()
    if not (length.isascii() and length.isdigit()):
        raise BadRequest(400, f"bad Content-Length: {length!r}")
    length = int(length)
    if length > MAX_BODY:
        raise BadRequest(413, f"the request is over {MAX_BODY} bytes")
    try:
        req = json.loads(rfile.read(length).decode("utf-8"))
    except UnicodeDecodeError as e:
        raise BadRequest(400, f"the request is not UTF-8: {e}") from None
    except (ValueError, RecursionError) as e:  # (JSONDecodeError is a ValueError)
        raise BadRequest(400, f"the request is not JSON: {e}") from None
    if not isinstance(req, dict):
        raise BadRequest(400, "the request is not a JSON object")
    text = req.get("text")
    if not isinstance(text, str):
        raise BadRequest(400, '"text" is not a string')
    mode = req.get("mode", "text")
    if mode not in MODES:
        raise BadRequest(400, f'"mode" is not one of {", ".join(MODES)}')
    nbest = req.get("nbest", 1)
    if type(nbest) is not int or not 1 <= nbest <= MAX_NBEST:
        raise BadRequest(400, f'"nbest" is not an integer from 1 to {MAX_NBEST}')
    signs = req.get("signs", True)
    if not isinstance(signs, bool):
        raise BadRequest(400, '"signs" is not true or false')
    return {"text": text, "mode": mode, "nbest": nbest, "signs": signs}


def tree_json(e: ET.Element) -> dict:
    """A `cons` or `tok` element as {"tag", "attrs", "children", "text"}."""
    return {"tag": e.tag, "attrs": dict(e.attrib), "text": e.text or "",
            "children": [tree_json(c) for c in e if c.tag in ("cons", "tok")]}


def sign_json(sign: str | None) -> dict | None:
    """The signs of a parse: the nodes of their graph (see
    SentenceOutput::write_signs) and the node of each phrase's sign by its id."""
    if sign is None:
        return None
    s = json.loads(sign)
    ids = {}

    def walk(e):
        if "sign" in e:
            ids[e["attrs"]["id"]] = e["sign"]
        for c in e.get("children", []):
            walk(c)

    for t in s["trees"]:
        walk(t)
    return {"nodes": s["nodes"], "ids": ids}


def result_json(r: EnjuResult) -> dict:
    parses = []
    for p in r.parses:
        root = ET.fromstring(p.xml)
        parses.append({"score": p.score, "attrs": dict(root.attrib),
                       "trees": [tree_json(c) for c in root if c.tag in ("cons", "tok")],
                       "relations": p.relations, "xml": p.xml, "so": p.so, "json": p.json, "dep": p.dep,
                       "sign": sign_json(p.sign)})
    kind = {enju_parser.SUCCESS: "success", enju_parser.FRAGMENTAL: "fragmental"}.get(r.status, "failure")
    return {"text": r.text, "status": r.status, "kind": kind,
            "words": [{"surface": w.surface, "base": w.base, "pos": w.pos} for w in r.words],
            "parses": parses}


def make_handler(pipeline: EnjuPipeline):
    page = files(__package__).joinpath("web/index.html").read_bytes()

    class Handler(BaseHTTPRequestHandler):
        timeout = 10  # seconds to wait for a client, which would hold up the others

        def do_GET(self):
            if urlsplit(self.path).path in ("/", "/index.html"):
                self.send(200, "text/html; charset=utf-8", page)
            else:
                self.send(404, "text/plain", b"not found")

        def do_POST(self):
            if urlsplit(self.path).path != "/parse":
                return self.send(404, "text/plain", b"not found")
            try:
                req = read_request(self.headers, self.rfile)
            except BadRequest as e:
                return self.send(e.code, "application/json", json.dumps({"error": str(e)}).encode())
            except TimeoutError:
                return self.send(408, "application/json", json.dumps({"error": "timed out"}).encode())
            try:
                results, left_out = parse_request(pipeline, req)
                answer = {"sentences": [result_json(r) for r in results], "left_out": left_out}
                code, body = 200, json.dumps(answer).encode()
            except Exception as e:  # noqa: BLE001 - reported to the page, and logged
                log(traceback.format_exc().rstrip())
                code, body = 500, json.dumps({"error": str(e)}).encode()
            self.send(code, "application/json", body)

        def send(self, code: int, ctype: str, body: bytes):
            try:
                self.send_response(code)
                self.send_header("Content-Type", ctype)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
            except OSError as e:  # the client is gone, or too slow
                self.close_connection = True
                log(f"{self.address_string()} response not sent: {e}")

        def log_message(self, fmt, *args):
            log(f"{self.address_string()} {fmt % args}")

    return Handler


def parse_request(pipeline: EnjuPipeline, req: dict) -> tuple[list[EnjuResult], int]:
    """The results of the sentences of a request, and the number of its
    sentences left out: those over the bound on parses (MAX_PARSES), or not
    parsed within PARSE_TIME.  (Requests are handled one at a time.)"""
    text, mode, nbest, signs = req["text"], req["mode"], req["nbest"], req["signs"]
    if mode == "tokenized":
        text, sents = word_sentences([line.split() for _, line in lines(text)])
    else:
        text = clean(text)
        sents = line_sentences(text) if mode == "lines" else sentences(text)
    n = max(1, MAX_PARSES // nbest)
    # ids from s0 in each answer (in the output's thread, which may still be
    # writing the sentences of a request cut at its deadline)
    pipeline.writer.submit(pipeline.enju_output.reset_ids).result()
    deadline = time.monotonic() + PARSE_TIME
    results = []
    # (in small batches: the results come as they are parsed, and few are
    # lost at the deadline)
    for r in pipeline.parse_iter(text, sents[:n], ByteOffsets(text, 0), batch_size=4, nbest=nbest, signs=signs):
        results.append(r)
        if time.monotonic() > deadline:
            break  # (the sentences not yet parsed are dropped)
    return results, len(sents) - len(results)


def main(args, load):
    """Serves on `args.host` and `args.port` with the pipeline that `load`
    gives (loaded once the address is taken)."""
    try:
        server = _Server((args.host, args.port), BaseHTTPRequestHandler)
    except OSError as e:
        sys.exit(f"enju: {args.host}:{args.port}: {e.strerror or e}")
    pipeline = load()
    freeze_loaded()
    server.RequestHandlerClass = make_handler(pipeline)
    log(f"serving on http://{args.host}:{server.server_port}/")
    with pipeline, server:
        server.serve_forever()


class _Server(HTTPServer):
    # connections waiting while a request is handled (one at a time)
    request_queue_size = 128

    def handle_error(self, request, client_address):
        log(f"{client_address[0]} " + traceback.format_exc().rstrip())


def log(text: str):
    """Writes a line of the log (the standard error); when it cannot be
    written (e.g. its reader is gone), the server goes on without it."""
    try:
        print(text, file=sys.stderr, flush=True)
    except OSError:
        os.dup2(os.open(os.devnull, os.O_WRONLY), sys.stderr.fileno())
