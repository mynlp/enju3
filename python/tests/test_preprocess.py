"""Sentence splitting and tokenization (enju.preprocess): the offsets of the
sentences and tokens are characters of the text.

Run with `uv run --with pytest pytest tests/test_preprocess.py`.
"""

import pytest

from enju.preprocess import clean, detokenize, line_sentences, sentences, token_sentences, word_sentences


def test_running_text():
    text = "  John runs. Mary (Zo\u00eb's friend) walks!  He didn't.\n\nThe end"
    sents = sentences(text)
    assert [text[s.start:s.end] for s in sents] == [
        "John runs.", "Mary (Zo\u00eb's friend) walks!", "He didn't.", "The end"]
    # the final period (or ? !) is not given to the parser
    assert [[t.surface for t in s.tokens] for s in sents] == [
        ["John", "runs"], ["Mary", "(", "Zo\u00eb", "'s", "friend", ")", "walks"], ["He", "did", "n't"],
        ["The", "end"]]
    assert all(text[t.start:t.end] == t.surface for s in sents for t in s.tokens)
    # abbreviations (learned, and ABBREVIATIONS); a line break (LF, CR or CRLF) ends a sentence
    text = "Mr. Smith met Dr. Jones at 5 p.m. in the U.S. today. He left\rShe ran.\r\nNo"
    assert [text[s.start:s.end] for s in sentences(text)] == [
        "Mr. Smith met Dr. Jones at 5 p.m. in the U.S. today.", "He left", "She ran.", "No"]
    text = "Prof. Lee came on Jan. 5, e.g. by car. See Fig. 2."
    assert [text[s.start:s.end] for s in sentences(text)] == ["Prof. Lee came on Jan. 5, e.g. by car.", "See Fig. 2."]


def test_one_per_line():
    text = "John runs.\n\n  Zoë walks  \nA. B.\n"
    sents = line_sentences(text)
    assert [text[s.start:s.end] for s in sents] == ["John runs.", "", "  Zoë walks", "A. B."]
    assert [[t.surface for t in s.tokens] for s in sents] == [
        ["John", "runs"], [], ["Zoë", "walks"], ["A.", "B"]]
    assert all(text[t.start:t.end] == t.surface for s in sents for t in s.tokens)
    # quotes in the Penn Treebank style; the final period also before closing ones
    text = 'Mary said "hi."\nHe left (quickly.)'
    sents = line_sentences(text)
    assert [[t.surface for t in s.tokens] for s in sents] == [
        ["Mary", "said", "``", "hi", "\'\'"], ["He", "left", "(", "quickly", ")"]]
    assert [text[t.start:t.end] for t in sents[0].tokens[2:]] == ['"', "hi", '"']
    # tokenized: words separated by spaces, as they are
    text = "John ( runs ) .\nMary walks !"
    sents = token_sentences(text)
    assert [[t.surface for t in s.tokens] for s in sents] == [["John", "(", "runs", ")"], ["Mary", "walks"]]
    assert sents[1].start == text.index("Mary") and sents[1].tokens[1].end == text.index(" !")
    # a line break is LF, CR or CRLF
    text = "a b\rc d\r\n\ne\n"
    assert [text[s.start:s.end] for s in line_sentences(text)] == ["a b", "c d", "", "e"]
    assert [[t.surface for t in s.tokens] for s in token_sentences(text)] == [["a", "b"], ["c", "d"], [], ["e"]]
    # lists of words, as they are: spaces and line breaks inside words kept,
    # empty words left out, an empty sentence an empty line
    text, sents = word_sentences([["New York", "", "runs", "."], [], ["a\nb"]])
    assert text == "New York runs .\n\na\nb"
    assert [[t.surface for t in s.tokens] for s in sents] == [["New York", "runs"], [], ["a\nb"]]
    assert all(text[t.start:t.end] == t.surface for s in sents for t in s.tokens)
    assert [text[s.start:s.end] for s in sents] == ["New York runs .", "", "a\nb"]


def test_clean():
    # characters that XML does not allow, by characters of the same length in UTF-8
    text = "a\x00b\x1b[0m\x7f\tc\r\nd\ufffe\uffff\ud800 \u0085"
    cleaned = clean(text)
    assert cleaned == "a b [0m \tc\r\nd\ufffd\ufffd\ufffd \u0085"
    assert len(cleaned) == len(text)
    assert len(cleaned.encode()) == len(text.replace("\ud800", "\ufffd").encode())
    _, sents = word_sentences([["\x00", "a\x01b"]])
    assert [t.surface for t in sents[0].tokens] == ["a b"]



def test_detokenize():
    words = "`` He ( John ) does n't , '' she said .".split()
    assert detokenize(words) == '"He (John) doesn\'t," she said.'


if __name__ == "__main__":
    raise SystemExit(pytest.main([__file__, "-q"]))
