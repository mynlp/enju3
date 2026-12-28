"""Base forms of English words for the Enju grammar: the same function for making its training data (enju-devel)
and for the parser's output.

lemminflect with the word's Penn Treebank POS tag, in lower case.
Contractions are expanded first ("n't" -> "not", "'s" as a verb -> "is" ->
"be"); the possessive "'s" (POS) stays "'s".  Words of other POS tags (and
words of open classes that lemminflect does not know, unless inflected) are
their own base forms.
"""

from functools import lru_cache

from lemminflect import getLemma

INFLECTED = {"NNS", "NNPS", "VBD", "VBN", "VBG", "VBZ", "JJR", "JJS", "RBR", "RBS"}

# Contractions as the words they stand for, by POS tag (None: any).
CONTRACTIONS = {
    ("n't", None): "not", ("'m", None): "am", ("'re", None): "are", ("'ve", None): "have",
    ("'ll", None): "will", ("ca", "MD"): "can", ("wo", "MD"): "will", ("sha", "MD"): "shall",
    ("'s", "VBZ"): "is", ("'d", "MD"): "would", ("'d", "VBD"): "had",
}


@lru_cache(maxsize=1 << 16)
def enju_base_form(word: str, pos: str) -> str:
    """The base form (in lower case) of a word with its Penn Treebank POS tag."""
    w = word.lower()
    w = CONTRACTIONS.get((w, pos)) or CONTRACTIONS.get((w, None)) or w
    upos = _upos(pos)
    if upos is not None:
        # Rules for unknown words only for inflected forms (they mangle e.g. "Café").
        lemmas = getLemma(w if upos != "PROPN" else word, upos=upos, lemmatize_oov=pos in INFLECTED)
        if lemmas:
            return lemmas[0].lower()
    return w


def _upos(pos: str) -> str | None:
    if pos in ("NNP", "NNPS"):
        return "PROPN"
    if pos.startswith("NN"):
        return "NOUN"
    if pos.startswith("VB") or pos == "MD":
        return "VERB"
    if pos.startswith("JJ"):
        return "ADJ"
    if pos.startswith("RB"):
        return "ADV"
    return None
