import hashlib
import os

import libipld
import pytest
from conftest import load_car_fixture

_REPO_CAR_PATH = os.path.join(os.path.dirname(__file__), '..', 'data', 'repo.car')


@pytest.fixture(scope='session')
def car() -> bytes:
    return load_car_fixture('', _REPO_CAR_PATH)


@pytest.fixture(scope='session')
def decoded_car(car) -> tuple:
    return libipld.decode_car(car)


def _cid(block: dict) -> libipld.CID:
    return libipld.CID(bytes.fromhex('01711220') + hashlib.sha256(libipld.encode_dag_cbor(block)).digest())


@pytest.mark.benchmark_main
def test_encode_car(benchmark, decoded_car) -> None:
    header, blocks = decoded_car

    car = benchmark(libipld.encode_car, header['roots'], blocks)

    assert libipld.decode_car(car) == (header, blocks)


def test_encode_car_verify(decoded_car) -> None:
    header, blocks = decoded_car

    assert libipld.encode_car(header['roots'], blocks, verify=True) == libipld.encode_car(header['roots'], blocks)


def test_encode_car_layout() -> None:
    block = {'hello': 'world'}
    cid = _cid(block)
    header = libipld.encode_dag_cbor({'roots': [cid], 'version': 1})
    data = libipld.encode_dag_cbor(block)

    car = libipld.encode_car([cid], {cid: block})

    assert car == bytes([len(header)]) + header + bytes([len(bytes(cid)) + len(data)]) + bytes(cid) + data


def test_encode_car_keeps_block_order() -> None:
    blocks = {_cid({'n': n}): {'n': n} for n in (3, 1, 2)}

    _, decoded = libipld.decode_car(libipld.encode_car([next(iter(blocks))], blocks))

    assert list(decoded) == list(blocks)


def test_encode_car_long_block_length() -> None:
    block = {'text': 'x' * 300}

    _, decoded = libipld.decode_car(libipld.encode_car([_cid(block)], {_cid(block): block}, verify=True))

    assert decoded == {_cid(block): block}


def test_encode_car_verify_rejects_block_not_matching_cid() -> None:
    blocks = {_cid({'a': 1}): {'a': 2}}

    assert libipld.decode_car(libipld.encode_car(list(blocks), blocks))[1] == blocks
    with pytest.raises(ValueError, match=r'Failed to verify CAR block. Block bafy\w+ does not match its CID'):
        libipld.encode_car(list(blocks), blocks, verify=True)


def test_encode_car_rejects_empty_roots() -> None:
    with pytest.raises(ValueError, match='Roots is empty'):
        libipld.encode_car([], {})


@pytest.mark.parametrize('roots', [['bafyreie5737gdxlw5i64vzichcalba3z2v5n6icifvx5xytvske7mr3hpm'], [b'\x01'], [None]])
def test_encode_car_rejects_root_that_is_not_cid(roots) -> None:
    with pytest.raises(TypeError, match='CAR roots must be CID'):
        libipld.encode_car(roots, {})


def test_encode_car_rejects_block_key_that_is_not_cid() -> None:
    with pytest.raises(TypeError, match='CAR block keys must be CID'):
        libipld.encode_car([_cid({})], {bytes(_cid({})): {}})


def test_encode_car_rejects_non_dag_cbor_cid() -> None:
    raw_cid = libipld.CID(bytes.fromhex('01551220') + bytes(32))  # codec 0x55 (raw)

    with pytest.raises(ValueError, match='Unsupported codec'):
        libipld.encode_car([raw_cid], {raw_cid: {}})


def test_encode_car_rejects_unencodable_block() -> None:
    cid = _cid({})

    with pytest.raises(ValueError, match='Failed to encode CAR block'):
        libipld.encode_car([cid], {cid: {'a': object()}})


def test_encode_car_raises_recursion_error() -> None:
    block: list = []
    for _ in range(10_000):
        block = [block]
    cid = _cid({})

    with pytest.raises(RecursionError):
        libipld.encode_car([cid], {cid: block})


@pytest.mark.parametrize('size', [0, 80, 90, 100, 16300, 16340, 16400, 3 << 20])
def test_encode_car_section_sizes(size) -> None:
    blocks = {}
    for i in range(3):
        block = {'data': bytes([i]) * size}
        blocks[_cid(block)] = block
    root = next(iter(blocks))

    header, decoded = libipld.decode_car(libipld.encode_car([root], blocks, verify=True), verify=True)

    assert header['roots'] == [root]
    assert decoded == blocks
