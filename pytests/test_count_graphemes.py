from __future__ import annotations

import os

import libipld
import pytest

_UNICODE_DATA_DIR = os.path.join(os.path.dirname(__file__), '..', 'data', 'unicode')


def _load_grapheme_break_tests() -> list[tuple[str, int]]:
    path = os.path.join(_UNICODE_DATA_DIR, f'GraphemeBreakTest-{libipld.UNICODE_VERSION}.txt')
    with open(path, encoding='utf-8') as f:
        samples = [line.split('#')[0].strip() for line in f]

    return [_parse_grapheme_break_test(sample) for sample in samples if sample]


def _parse_grapheme_break_test(sample: str) -> tuple[str, int]:
    """Parse '÷ 000D × 000A ÷ 0061 ÷' to ('\\r\\na', 2)."""
    code_points = sample.replace('÷', ' ').replace('×', ' ').split()
    text = ''.join(chr(int(code_point, 16)) for code_point in code_points)

    return text, sample.count('÷') - 1


def test_count_graphemes_unicode_break_test() -> None:
    samples = _load_grapheme_break_tests()
    assert len(samples) == 766

    failed = [(text, count) for text, count in samples if libipld.count_graphemes(text) != count]
    assert failed == []


@pytest.mark.parametrize(
    'text,count',
    [
        ('', 0),
        ('a', 1),
        ('hello world', 11),
        ('\x00\x7f', 2),
        ('\r\n', 1),
        ('\n\r', 2),
        ('\r\r\n\n', 3),
        ('a\r\nb\r\n', 4),
        ('\r\né', 2),
    ],
)
def test_count_graphemes_ascii_and_crlf(text, count) -> None:
    assert libipld.count_graphemes(text) == count


@pytest.mark.parametrize(
    'text,count',
    [
        ('e\u0301', 1),
        ('a' + '\u0301' * 1000, 1),
        ('\U0001f468\u200d\U0001f469\u200d\U0001f467\u200d\U0001f467', 1),
        ('\U0001f44d\U0001f3fd', 1),
        ('\u2764\ufe0f\u200d\U0001f525', 1),
        ('1\ufe0f\u20e3', 1),
        ('\U0001f1fa\U0001f1e6\U0001f1e9\U0001f1ea', 2),
        ('\U0001f1fa\U0001f1e6\U0001f1e9', 2),
        ('\U0001f3f4\U000e0067\U000e0062\U000e0065\U000e006e\U000e0067\U000e007f', 1),
        ('\u1112\u1161\u11ab\u1100\u1173\u11af', 2),
        ('\ud55c\uae00', 2),
        ('\u0928\u092e\u0938\u094d\u0924\u0947', 3),
        ('\u0915\u094d\u200d\u0937', 1),
        ('\u0915\u094d\u200c\u0937', 2),
        ('\u0e01\u0e33', 1),
        ('\u200b\u200b', 2),
        (
            'a~\xf6\xf1\xa9\u2f58\u260e\U000132d3\U0001f600\U0001f468\u200d\U0001f469\u200d\U0001f467\u200d\U0001f467',
            10,
        ),
    ],
)
def test_count_graphemes_non_ascii(text, count) -> None:
    assert libipld.count_graphemes(text) == count


@pytest.mark.parametrize('text', ['\ud800', '\udfff!', 'abc\ud83d', '\ude00\ud83d', '\U0001f600\ud83d'])
def test_count_graphemes_lone_surrogate_error(text) -> None:
    with pytest.raises(UnicodeEncodeError) as exc_info:
        libipld.count_graphemes(text)

    assert isinstance(exc_info.value, ValueError)
    assert 'surrogates not allowed' in str(exc_info.value)


def test_count_graphemes_every_code_point() -> None:
    for code_point in range(0x110000):
        if not 0xD800 <= code_point <= 0xDFFF:
            assert libipld.count_graphemes(chr(code_point)) == 1


def test_count_graphemes_str_subclass() -> None:
    class Text(str):
        pass

    assert libipld.count_graphemes(Text('\xe9\r\n')) == 2


def test_count_graphemes_kwargs() -> None:
    assert libipld.count_graphemes(text='abc') == 3


@pytest.mark.benchmark_main
@pytest.mark.parametrize(
    'text',
    [
        'The quick brown fox jumps over the lazy dog.\r\n' * 6,
        'The quick brown fox \u2014 jumps over the lazy dog \U0001f98a ' * 6,
        '\u041f\u0440\u0438\u0432\u0435\u0442, \u043c\u0438\u0440! ' * 20,
        '\u4eca\u65e5\u306f\u4e16\u754c\u3002' * 50,
        '\u0928\u092e\u0938\u094d\u0924\u0947 ' * 70,
        '\U0001f468\u200d\U0001f469\u200d\U0001f467\u200d\U0001f467\U0001f1fa\U0001f1e6\U0001f44d\U0001f3fd' * 40,
    ],
    ids=['ascii', 'mostly_ascii', 'cyrillic', 'japanese', 'hindi', 'emoji'],
)
def test_count_graphemes_post(benchmark, text) -> None:
    assert benchmark(libipld.count_graphemes, text) > 0
