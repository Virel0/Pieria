"""What `compare_history.py` names, on results made up here."""
import unittest

import compare_history as history


def row(wall=1.0, peak=100_000, verdict="right", job="decode: a"):
    if verdict != "right":
        return dict(job=job, verdict=verdict, note="why")
    return dict(job=job, verdict=verdict, ours=dict(wall=wall, peak=peak),
                theirs=dict(wall=2.0, peak=200_000))


def runs(*rows):
    return [history.shares([r]) for r in rows]


class History(unittest.TestCase):
    def test_a_slower_or_heavier_job_is_named_against_the_usual_share(self):
        past = runs(row(1.0), row(1.1), row(0.9))
        self.assertEqual(history.worse([row(1.15)], past), {})
        self.assertIn("0.65 of ffmpeg's time, usually 0.50",
                      history.worse([row(1.3)], past)["decode: a"])
        self.assertIn("memory", history.worse([row(peak=130_000)], past)["decode: a"])

    def test_a_whole_machine_being_slower_is_not(self):
        both = row(3.0)
        both["theirs"]["wall"] = 6.0
        self.assertEqual(history.worse([both], runs(*[row()] * 3)), {})

    def test_noise_of_short_jobs_and_too_few_runs_are_not(self):
        short = row(0.02)
        short["theirs"]["wall"] = 0.1
        slower = row(0.04)
        slower["theirs"]["wall"] = 0.1
        self.assertEqual(history.worse([slower], runs(*[short] * 3)), {})
        self.assertEqual(history.worse([row(1.9)], runs(row(), row())), {})

    def test_a_job_no_longer_right_is_named_at_once_and_a_new_one_never(self):
        for verdict in ("wrong", "failed", "not handled"):
            self.assertIn(verdict, history.worse([row(verdict=verdict)], runs(row()))["decode: a"])
        self.assertEqual(history.worse([row(verdict="not handled")], []), {})
        self.assertEqual(history.worse([row()], runs(row(verdict="not handled"))), {})

    def test_only_the_last_runs_count(self):
        old, new = [row(0.5)] * 9, [row(1.0)] * history.BACK
        self.assertEqual(history.worse([row(1.05)], runs(*old, *new)), {})


if __name__ == "__main__":
    unittest.main()
