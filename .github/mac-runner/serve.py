#!/usr/bin/env python3
"""Runs OpenNOW's GitHub jobs that need a Mac, each in a new virtual Mac that is deleted afterwards.

See docs/mac-runner.md. The Mac runs its own copy of this folder, so a change in the repository does
nothing until the owner installs it.
"""

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import time

REPOSITORY = "volturine/OpenNOW"
HOME = Path.home() / "opennow-ci-vm"
TART = HOME / "tools/tart.app/Contents/MacOS/tart"
SOFTNET = Path("/usr/local/libexec/opennow-ci")
GH = shutil.which("gh", path="/opt/homebrew/bin:/opt/local/bin:/usr/local/bin")
VM = "job"
RUNNER_PREFIX = "opennow-vm-"
POLL_SECONDS = 15
PICKUP_SECONDS = 180
JOB_SECONDS = 130 * 60
# "@host" is this Mac. softnet itself blocks private addresses; 100.64.0.0/10 is Tailscale.
BLOCKED = "@host,100.64.0.0/10"
ENVIRONMENT = {**os.environ, "TART_HOME": str(HOME / "tart"), "PATH": f"{SOFTNET}:/usr/bin:/bin:/usr/sbin:/sbin"}

# Each label has its own disk with downloads and compiled code, and the job results that keep its changes.
RELEASES = "opennow-mac"
CHECKS = "opennow-mac-checks"
DISKS = {RELEASES: ("release", {"success"}), CHECKS: ("checks", {"success", "failure"})}


def log(message):
    print(time.strftime("%F %T"), message, flush=True)


def github(path, *arguments):
    result = subprocess.run([GH, "api", f"repos/{REPOSITORY}/{path}", *arguments],
                            capture_output=True, text=True, timeout=60)
    if result.returncode:
        raise RuntimeError(f"GitHub refused {path}: {result.stderr.strip()[:300]}")
    return json.loads(result.stdout) if result.stdout.strip() else None


def tart(*arguments, timeout=60, check=True, **options):
    return subprocess.run([TART, *arguments], env=ENVIRONMENT, timeout=timeout, check=check,
                          capture_output=True, text=True, **options)


def on_main(sha):
    return github(f"compare/main...{sha}")["status"] in ("behind", "identical")


def accepted_label(run):
    """The label a workflow run may use, or None. GitHub reports these fields; the run cannot change them."""
    workflow, event, branch = run["path"].split("@")[0], run["event"], run["head_branch"] or ""
    if (run["head_repository"] or {}).get("full_name") != REPOSITORY:
        return None
    if workflow == ".github/workflows/qt-ci.yml" and event == "pull_request":
        return CHECKS
    if workflow == ".github/workflows/qt-release.yml" and event == "push" and re.fullmatch(r"v\d+\.\d+\.\d+", branch):
        return RELEASES if on_main(run["head_sha"]) else None
    if workflow == ".github/workflows/ios-testflight.yml" and event in ("push", "workflow_dispatch") and branch == "main":
        return RELEASES if on_main(run["head_sha"]) else None
    return None


def jobs_of(run):
    return github(f"actions/runs/{run['id']}/jobs?per_page=100")["jobs"]


def next_job():
    """The queued job to run next, as (label, job): releases first, then the oldest."""
    waiting = []
    for status in ("queued", "in_progress"):
        for run in github(f"actions/runs?status={status}&per_page=50")["workflow_runs"]:
            jobs = [job for job in jobs_of(run) if job["status"] == "queued" and set(job["labels"]) & set(DISKS)]
            if not jobs:
                continue
            label = accepted_label(run)
            waiting += [(label != RELEASES, job["created_at"], job["id"], label, job)
                        for job in jobs if label and job["labels"] == [label]]
    return min(waiting)[3:] if waiting else None


def job_on(runner, label):
    """The job GitHub gave to a runner, or None while GitHub does not show it yet.

    A runner has only a label, so GitHub can give it another waiting job with that label. That is fine
    for the next pull request, but not for a job that would not have got a virtual Mac by itself.
    """
    for run in github("actions/runs?status=in_progress&per_page=50")["workflow_runs"]:
        for job in jobs_of(run):
            if job["runner_name"] == runner:
                if accepted_label(run) != label:
                    raise PermissionError(f"Ended a job that may not run here: {job['html_url']}")
                return job
    return None


def remove_vm():
    tart("stop", VM, check=False)
    tart("delete", VM, check=False)


def remove_runners():
    """GitHub removes a runner after its job, but not one that never got a job."""
    for runner in github("actions/runners?per_page=100")["runners"]:
        if runner["name"].startswith(RUNNER_PREFIX) and not runner["busy"]:
            github(f"actions/runners/{runner['id']}", "-X", "DELETE")


def guest(command, **options):
    return tart("exec", *(["-i"] if "input" in options else []), VM, "/bin/bash", "-c", command, **options)


def guest_true(command):
    try:
        return guest(command, timeout=15, check=False).returncode == 0
    except subprocess.TimeoutExpired:
        return False


def wait_for(condition, seconds, what):
    end = time.monotonic() + seconds
    while not condition():
        if time.monotonic() > end:
            raise RuntimeError(f"{what} took more than {seconds} seconds")
        time.sleep(2)


def run_job(label, job):
    name, keep = DISKS[label]
    disk = HOME / "disks" / f"{name}.asif"
    # The job works on a copy of the disk (instant on APFS), which replaces the disk only when GitHub
    # confirms that this virtual Mac ran the job it was started for.
    copy = HOME / "disks" / "job.asif"
    copy.unlink(missing_ok=True)
    if not disk.exists():
        subprocess.run(["/usr/sbin/diskutil", "image", "create", "blank", "--format", "ASIF", "--size", "80G",
                        "--volumeName", "opennow-cache", "--fs", "APFS", disk], check=True, capture_output=True)
    subprocess.run(["/bin/cp", "-c", disk, copy], check=True)

    runner = f"{RUNNER_PREFIX}{job['id']}-{int(time.time())}"
    here = Path(__file__).resolve().parent
    remove_vm()
    tart("clone", "image", VM)
    with open(HOME / "logs" / "vm.log", "w") as output:
        machine = subprocess.Popen(
            [TART, "run", VM, "--no-graphics", "--no-audio", "--no-clipboard", "--disk", copy,
             "--net-softnet", f"--net-softnet-block={BLOCKED}"],
            env=ENVIRONMENT, stdin=subprocess.DEVNULL, stdout=output, stderr=output)
    try:
        def ready():
            if machine.poll() is not None:
                raise RuntimeError("The virtual Mac did not start; see logs/vm.log")
            return guest_true("test -d /Volumes/opennow-cache")
        wait_for(ready, 180, "Starting the virtual Mac")
        guest("exec /bin/bash -s", input=(here / "guest-job.sh").read_text(), timeout=300)

        # A configuration for one job: the virtual Mac never sees a credential of this Mac.
        configuration = github("actions/runners/generate-jitconfig", "-X", "POST", "-f", f"name={runner}",
                               "-F", "runner_group_id=1", "-f", f"labels[]={label}",
                               "-f", "work_folder=../../../Volumes/opennow-cache/work")["encoded_jit_config"]
        # Only the runner's service script reads .path by itself.
        guest('cd ~/actions-runner; configuration=$(cat); export PATH="$(cat .path)"; '
              '(nohup ./run.sh --jitconfig "$configuration" > ~/runner.log 2>&1; touch ~/finished) '
              '< /dev/null > /dev/null 2>&1 &', input=configuration)
        started = time.monotonic()
        picked_up = known = False
        while not guest_true("test -e ~/finished"):
            if machine.poll() is not None:
                raise RuntimeError("The virtual Mac stopped during the job")
            picked_up = picked_up or guest_true("ls ~/actions-runner/_diag/Worker_*")
            if picked_up and not known:
                try:
                    found = job_on(runner, label)
                    job, known = found or job, bool(found)
                except (RuntimeError, subprocess.TimeoutExpired):
                    pass  # GitHub did not answer; ask again.
            seconds = time.monotonic() - started
            if seconds > (JOB_SECONDS if picked_up else PICKUP_SECONDS):
                raise RuntimeError("The job took too long" if picked_up else "No job arrived")
            time.sleep(3)
        guest("rm -rf /Volumes/opennow-cache/work; sync", timeout=120)
        tart("stop", VM, "--timeout", "60", timeout=90)
        machine.wait(timeout=30)
    finally:
        if machine.poll() is None:
            remove_vm()
            machine.wait(timeout=30)

    result = github(f"actions/jobs/{job['id']}")
    if result["runner_name"] == runner and result["conclusion"] in keep:
        copy.replace(disk)
        log(f"Job {job['id']}: {result['conclusion']}, kept its {name} disk")
    else:
        log(f"Job {job['id']}: {result['conclusion']} on {result['runner_name']}, dropped its {name} disk")


def main():
    os.umask(0o077)
    (HOME / "logs").mkdir(exist_ok=True)
    (HOME / "disks").mkdir(exist_ok=True)
    log("Waiting for jobs")
    clean = False
    while True:
        try:
            if not clean:
                remove_vm()
                (HOME / "disks" / "job.asif").unlink(missing_ok=True)
                remove_runners()
                clean = True
            found = next_job()
            if found:
                label, job = found
                log(f"Job {job['id']} ({label}): {job['name']}, {job['html_url']}")
                clean = False
                run_job(label, job)
                continue
        except Exception as error:  # GitHub or the network being away must not end the service.
            log(f"Failed: {error}")
            if isinstance(error, subprocess.CalledProcessError):
                log((error.stderr or "").strip()[-2000:])
            time.sleep(45)
        time.sleep(POLL_SECONDS)


if __name__ == "__main__":
    sys.exit(main())
