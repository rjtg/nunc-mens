import unittest

from benchmarks.performance.microbench import compare, distribution


def samples(*timings, units=384):
    return [
        {"unit": "vectors", "units": units, "iterations": 2, "warmup": 3,
         "elapsed_ns": [ns * 4], "cpu_ns": [ns * 2]}
        for ns in timings
    ]


class ComparisonTests(unittest.TestCase):
    def test_batch_times_normalize_to_one_workload(self):
        self.assertEqual(distribution(samples(100, 120)), [100, 120])
        self.assertEqual(distribution(samples(100, 120), "wall"), [200, 240])

    def test_repeated_samples_can_signal_a_real_difference(self):
        change, threshold, signal = compare(samples(100, 101, 102), samples(120, 121, 122))
        self.assertGreater(change, threshold)
        self.assertEqual(signal, "slower")
        self.assertEqual(compare(samples(120, 121, 122), samples(100, 101, 102))[2], "faster")

    def test_noise_and_the_practical_floor_prevent_signals(self):
        self.assertEqual(compare(samples(99, 100, 101), samples(102, 103, 104))[2], "inconclusive")
        self.assertEqual(compare(samples(95, 100, 112), samples(107, 111, 115))[2], "inconclusive")

    def test_fixture_and_replication_must_match(self):
        with self.assertRaisesRegex(ValueError, "fixture"):
            compare(samples(1, 2), samples(1, 2, units=768))
        with self.assertRaisesRegex(ValueError, "independent runs"):
            compare(samples(1), samples(1))


if __name__ == "__main__":
    unittest.main()
