import hashlib
import os

import libipld
import pytest
from conftest import load_car_fixture

_DID = os.environ.get('CAR_REPO_DID', 'did:plc:w4es6sfh43zlht3bgrzi5qzq')  # default is public bot in bsky.app
_REPO_CAR_PATH = os.path.join(os.path.dirname(__file__), '..', 'data', 'repo.car')


@pytest.fixture(scope='session')
def car() -> bytes:
    return load_car_fixture(_DID, _REPO_CAR_PATH)


@pytest.mark.benchmark_main
def test_decode_car(benchmark, car) -> None:
    header, blocks = benchmark(libipld.decode_car, car)

    assert 1 == header['version']
    assert isinstance(header['roots'], list)
    assert 1 == len(header['roots'])

    assert isinstance(blocks, dict)
    assert all(isinstance(k, libipld.CID) for k in blocks)
    assert all(len(bytes(k)) == 36 for k in blocks)
    assert header['roots'][0] in blocks
    assert all(isinstance(v, dict) for v in blocks.values())
    assert all(v for v in blocks.values())  # not empty dict


def test_decode_car_invalid_header_len() -> None:
    with pytest.raises(ValueError) as exc_info:
        libipld.decode_car(b'')

    assert 'Invalid uvarint' in str(exc_info.value)


def test_decode_car_invalid_header_type() -> None:
    with pytest.raises(ValueError) as exc_info:
        header_obj = libipld.encode_dag_cbor('strInsteadOfObj')
        libipld.decode_car(bytes([len(header_obj)]) + header_obj)

    assert 'Header must be a map' in str(exc_info.value)


def test_decode_car_invalid_header_version_key() -> None:
    with pytest.raises(ValueError) as exc_info:
        header_obj = libipld.encode_dag_cbor({'blabla': 'blabla'})
        libipld.decode_car(bytes([len(header_obj)]) + header_obj)

    assert 'Version is None' in str(exc_info.value)


def test_decode_car_invalid_header_version_value() -> None:
    with pytest.raises(ValueError) as exc_info:
        header_obj = libipld.encode_dag_cbor({'version': 2})
        libipld.decode_car(bytes([len(header_obj)]) + header_obj)

    assert 'Version must be 1' in str(exc_info.value)


@pytest.mark.parametrize('version', ['1', -1, 2**64 - 1])
def test_decode_car_invalid_header_version_type(version) -> None:
    with pytest.raises(ValueError) as exc_info:
        header_obj = libipld.encode_dag_cbor({'version': version})
        libipld.decode_car(bytes([len(header_obj)]) + header_obj)

    assert 'Version must be 1' in str(exc_info.value)


def test_decode_car_invalid_header_roots_key() -> None:
    with pytest.raises(ValueError) as exc_info:
        header_obj = libipld.encode_dag_cbor({'version': 1})
        libipld.decode_car(bytes([len(header_obj)]) + header_obj)

    assert 'Roots is None' in str(exc_info.value)


def test_decode_car_invalid_header_roots_value_type() -> None:
    with pytest.raises(ValueError) as exc_info:
        header_obj = libipld.encode_dag_cbor({'version': 1, 'roots': 123})
        libipld.decode_car(bytes([len(header_obj)]) + header_obj)

    assert 'Roots must be a list' in str(exc_info.value)


def test_decode_car_invalid_header_roots_value_empty_list() -> None:
    with pytest.raises(ValueError) as exc_info:
        header_obj = libipld.encode_dag_cbor({'version': 1, 'roots': []})
        libipld.decode_car(bytes([len(header_obj)]) + header_obj)

    assert 'Roots is empty' in str(exc_info.value)


def test_decode_car_invalid_block_cid() -> None:
    with pytest.raises(ValueError) as exc_info:
        header_obj = libipld.encode_dag_cbor({'version': 1, 'roots': ['blabla']})
        block1 = bytes([len(b'invalidSid')]) + b'invalidSid'

        libipld.decode_car(bytes([len(header_obj)]) + header_obj + block1)

    assert 'Failed to read CID of block' in str(exc_info.value)


def test_decode_car_invalid_block_utf8() -> None:
    header_obj = libipld.encode_dag_cbor({'version': 1, 'roots': ['blabla']})
    header = bytes([len(header_obj)]) + header_obj
    block_obj = bytes.fromhex('a1617365') + b'ab' + bytes.fromhex('eda0bd')  # {'s': 'ab\xed\xa0\xbd'}
    cid = bytes.fromhex('01711220') + bytes(32)
    block = bytes([len(cid) + len(block_obj)]) + cid + block_obj

    with pytest.raises(ValueError) as exc_info:
        libipld.decode_car(header + block)

    assert str(exc_info.value).startswith('Failed to read CAR block. UnicodeDecodeError:')
    assert 'utf-8' in str(exc_info.value)


def _car(cid: bytes, block_obj: bytes, roots=None) -> bytes:
    if roots is None:
        roots = [libipld.CID(bytes.fromhex('01711220') + bytes(32))]
    header_obj = libipld.encode_dag_cbor({'version': 1, 'roots': roots})
    block = cid + block_obj
    return bytes([len(header_obj)]) + header_obj + bytes([len(block)]) + block


def test_decode_car_links_are_cids() -> None:
    cid = bytes.fromhex('01711220') + bytes(32)
    header, blocks = libipld.decode_car(_car(cid, libipld.encode_dag_cbor({'a': libipld.CID(cid)})))

    assert header['roots'] == [libipld.CID(cid)]
    assert type(header['roots'][0]) is libipld.CID
    assert blocks == {libipld.CID(cid): {'a': libipld.CID(cid)}}


def test_decode_car_block_cid_with_overflowing_varint() -> None:
    # the multihash code is a 10-byte varint over 64 bits
    cid = bytes.fromhex('01719280808080808080800220') + bytes(32)

    with pytest.raises(ValueError) as exc_info:
        libipld.decode_car(_car(cid, libipld.encode_dag_cbor({})))

    assert str(exc_info.value) == 'Failed to read CID of block. Invalid CID: varint over 64 bits'


def test_decode_car_multiple_roots() -> None:
    cid = bytes.fromhex('01711220') + bytes(32)
    roots = [libipld.CID(cid), libipld.CID(bytes.fromhex('01711220') + b'\x01' * 32)]

    header, blocks = libipld.decode_car(_car(cid, libipld.encode_dag_cbor({}), roots))

    assert header['roots'] == roots
    assert list(blocks) == [libipld.CID(cid)]


@pytest.mark.parametrize('root', ['bafy', b'\x01\x71', 1])
def test_decode_car_root_that_is_not_a_link(root) -> None:
    cid = bytes.fromhex('01711220') + bytes(32)

    header, _ = libipld.decode_car(_car(cid, libipld.encode_dag_cbor({}), [root]))

    assert header['roots'] == [root]


def _sha256_cid(block_obj: bytes) -> bytes:
    return bytes.fromhex('01711220') + hashlib.sha256(block_obj).digest()


def test_decode_car_verify(car) -> None:
    assert libipld.decode_car(car, verify=True) == libipld.decode_car(car)


def test_decode_car_verify_rejects_tampered_block() -> None:
    block_obj = libipld.encode_dag_cbor({'text': 'hello'})
    tampered = libipld.encode_dag_cbor({'text': 'jello'})
    car = _car(_sha256_cid(block_obj), tampered)

    assert libipld.decode_car(car)[1] == {libipld.CID(_sha256_cid(block_obj)): {'text': 'jello'}}
    with pytest.raises(ValueError, match=r'Failed to verify CAR block. Block bafy\w+ does not match its CID'):
        libipld.decode_car(car, verify=True)


def test_decode_car_verify_rejects_unsupported_multihash() -> None:
    block_obj = libipld.encode_dag_cbor({'text': 'hello'})
    identity_cid = bytes.fromhex('01710005') + b'hello'

    with pytest.raises(ValueError, match='unsupported multihash'):
        libipld.decode_car(_car(identity_cid, block_obj), verify=True)


def test_decode_car_rejects_trailing_bytes_in_block() -> None:
    block_obj = libipld.encode_dag_cbor({'text': 'hello'})

    with pytest.raises(ValueError, match='Trailing bytes after the block'):
        libipld.decode_car(_car(_sha256_cid(block_obj), block_obj + b'\x00'))


def test_decode_car_rejects_block_longer_than_data() -> None:
    block_obj = libipld.encode_dag_cbor({'text': 'hello'})

    with pytest.raises(ValueError, match='Failed to read CAR block. Length exceeds the data'):
        libipld.decode_car(_car(_sha256_cid(block_obj), block_obj)[:-1])


def test_decode_car_rejects_trailing_bytes_in_header() -> None:
    header_obj = libipld.encode_dag_cbor({'version': 1, 'roots': [libipld.CID(bytes.fromhex('01711220') + bytes(32))]})

    with pytest.raises(ValueError, match='Trailing bytes after the header'):
        libipld.decode_car(bytes([len(header_obj) + 1]) + header_obj + b'\x00')


def test_decode_car_rejects_header_longer_than_data() -> None:
    header_obj = libipld.encode_dag_cbor({'version': 1, 'roots': [libipld.CID(bytes.fromhex('01711220') + bytes(32))]})

    with pytest.raises(ValueError, match='Failed to read CAR header. Length exceeds the data'):
        libipld.decode_car(bytes([len(header_obj) + 1]) + header_obj)


def test_decode_car_rejects_truncated_block_length() -> None:
    block_obj = libipld.encode_dag_cbor({'text': 'hello'})

    with pytest.raises(ValueError, match='Failed to read CAR block. Invalid uvarint'):
        libipld.decode_car(_car(_sha256_cid(block_obj), block_obj) + b'\x80')
