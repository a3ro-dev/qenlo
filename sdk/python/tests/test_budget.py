import numpy as np
import pytest

from qenlo import Collection, QenloError


def test_memory_budget_caps_rows_and_can_be_raised():
    rows = np.random.default_rng(0).standard_normal((2000, 64)).astype(np.float32)
    small = Collection.memory(64, max_load_bytes=200_000)
    with pytest.raises(QenloError):
        small.add_buffer(rows, list(range(2000)), user_ids=[0] * 2000, timestamps=[0] * 2000)
    big = Collection.memory(64, max_load_bytes=1 << 30)
    big.add_buffer(rows, list(range(2000)), user_ids=[0] * 2000, timestamps=[0] * 2000)
    assert big.search(rows[7], k=1).results[0].id == 7


def test_memory_budget_must_be_positive():
    with pytest.raises(ValueError):
        Collection.memory(4, max_load_bytes=0)


def test_memory_budget_must_fit_u64():
    with pytest.raises(ValueError):
        Collection.memory(4, max_load_bytes=1 << 64)
    with pytest.raises(ValueError):
        Collection.memory(4, max_load_bytes=True)


def test_vector_rejects_a_matrix_instead_of_taking_its_first_row():
    square = np.eye(3, dtype=np.float32)
    with Collection.memory(3) as db:
        with pytest.raises(ValueError):
            db.search(square)
        db.add_buffer(square, [1, 2, 3], user_ids=[0] * 3, timestamps=[0] * 3)
        assert db.search(square[1]).results[0].id == 2
