# SPDX-License-Identifier: MPL-2.0
"""Adapt the pinned Redis BIO dispatcher for a foreground event loop."""
from pathlib import Path
import re
import sys
root = Path(sys.argv[1]) / "src"
bio = root / "bio.c"
upstream = bio.read_text()

def cut(start, end, text=upstream):
    i = text.index(start)
    return text[i:text.index(end, i + len(start))]

includes = cut('#include "server.h"', 'static char* bio_worker_title')
mapping = cut('static unsigned int bio_job_to_worker[]', 'static pthread_t bio_threads')
types = cut('typedef struct bio_comp_item', 'void *bioProcessBackgroundJobs(void *arg);')
submit_wrappers = cut('void bioCreateLazyFreeJob', 'void *bioProcessBackgroundJobs(void *arg) {')
dispatch = cut('        int job_type = job->header.type;', '\n        zfree(job);')
dispatch = re.sub(r"            pthread_mutex_lock\(&bio_mutex_comp\);\n(.*?)\n            pthread_mutex_unlock\(&bio_mutex_comp\);\n\n            if \(write\(job_comp_pipe\[1\],\"A\",1\) != 1\) \{.*?\n            \}", r"\1", dispatch, flags=re.S)
assert "job_comp_pipe" not in dispatch and "pthread" not in dispatch
dispatch = "\n".join(line[4:] if line.startswith("    ") else line for line in dispatch.splitlines())
foreground = includes + mapping + types + '''
#define FOREGROUND_JOB_BUDGET 64
static list *bio_jobs[BIO_WORKER_NUM];
static list *bio_comp_list;
static unsigned long bio_jobs_counter[BIO_NUM_OPS];

void bioInit(void) {
    for (unsigned worker = 0; worker < BIO_WORKER_NUM; ++worker)
        bio_jobs[worker] = listCreate();
    bio_comp_list = listCreate();
}

void bioSubmitJob(int type, bio_job *job) {
    serverAssert(type >= 0 && type < BIO_NUM_OPS);
    job->header.type = type;
    listAddNodeTail(bio_jobs[bio_job_to_worker[type]], job);
    bio_jobs_counter[type]++;
}
''' + submit_wrappers + '\nstatic void processJob(bio_job *job) {\n' + dispatch + '''
    zfree(job);
}

static void processNextJob(unsigned worker) {
    listNode *node = listFirst(bio_jobs[worker]);
    bio_job *job = listNodeValue(node);
    int type = job->header.type;
    listDelNode(bio_jobs[worker], node);
    processJob(job);
    bio_jobs_counter[type]--;
}

int bioProcessForegroundJobs(void) {
    for (unsigned worker = 0; worker < BIO_WORKER_NUM; ++worker) {
        unsigned long count = listLength(bio_jobs[worker]);
        if (count > FOREGROUND_JOB_BUDGET)
            count = FOREGROUND_JOB_BUDGET;
        for (unsigned long index = 0; index < count; ++index)
            processNextJob(worker);
    }
    if (listLength(bio_comp_list)) {
        list *completed = bio_comp_list;
        bio_comp_list = listCreate();
        while (listLength(completed)) {
            listNode *node = listFirst(completed);
            bio_comp_item *response = listNodeValue(node);
            listDelNode(completed, node);
            response->func(response->arg, response->ptr);
            zfree(response);
        }
        listRelease(completed);
    }
    for (unsigned worker = 0; worker < BIO_WORKER_NUM; ++worker) {
        if (listLength(bio_jobs[worker]))
            return 1;
    }
    return 0;
}

unsigned long bioPendingJobsOfType(int type) {
    serverAssert(type >= 0 && type < BIO_NUM_OPS);
    return bio_jobs_counter[type];
}

void bioDrainWorker(int type) {
    serverAssert(type >= 0 && type < BIO_NUM_OPS);
    unsigned worker = bio_job_to_worker[type];
    while (listLength(bio_jobs[worker]))
        processNextJob(worker);
}

void bioKillThreads(void) {
    /* Foreground BIO uses the Redis main thread. */
}
'''
idx=upstream.index('#include "server.h"')
bio.write_text(upstream[:idx] + "#ifdef ASTER_REDIS_FOREGROUND_BIO\n" +
               foreground + "\n#else\n" + upstream[idx:] + "\n#endif\n")
header = root / "bio.h"
text = header.read_text()
line = "void bioInit(void);\n"
assert text.count(line) == 1
header.write_text(text.replace(line, line + "#ifdef ASTER_REDIS_FOREGROUND_BIO\nint bioProcessForegroundJobs(void);\n#endif\n"))
server = root / "server.c"
text = server.read_text()
line = "    int dont_sleep = connTypeHasPendingData(server.el);\n"
assert text.count(line)==1
server.write_text(text.replace(line,line+"#ifdef ASTER_REDIS_FOREGROUND_BIO\n    dont_sleep |= bioProcessForegroundJobs();\n#endif\n"))

text = server.read_text()
line = "    /* Reserve dedicated used_memory slots for main + IO threads (single-writer\n"
assert text.count(line) == 1
server.write_text(text.replace(line, """#ifdef ASTER_REDIS_FOREGROUND_BIO
    if (server.io_threads_num != 1) {
        serverLog(LL_WARNING, "Foreground BIO requires io-threads 1");
        exit(1);
    }
#endif

""" + line))
