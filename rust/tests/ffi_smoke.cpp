
#include "uzdoom_rs_core.h"

#include <atomic>
#include <cassert>
#include <chrono>
#include <cstdio>
#include <thread>
#include <vector>

static std::atomic<int> dependency_counter = 0;

void TaskA(void*)
{
    dependency_counter.fetch_add(1);
}

void TaskB(void*)
{
    dependency_counter.fetch_add(10);
}

void TaskC(void*)
{
    dependency_counter.fetch_add(100);
}

// ------------------------------------------------------------
// Test data
// ------------------------------------------------------------

struct JobData
{
    std::atomic<int>* counter;
    int value;
};

void IncrementJob(void* userData)
{
    auto* data = static_cast<JobData*>(userData);

    data->counter->fetch_add(data->value);
}

// ------------------------------------------------------------
// Group isolation test
// ------------------------------------------------------------

struct DelayJobData
{
    std::atomic<int>* counter;
    int delayMs;
};

void DelayJob(void* userData)
{
    auto* data = static_cast<DelayJobData*>(userData);

    std::this_thread::sleep_for(
        std::chrono::milliseconds(data->delayMs)
    );

    data->counter->fetch_add(1);
}

// ------------------------------------------------------------
// Main
// ------------------------------------------------------------

int main()
{
    std::printf("=== UZDoom-RS FFI Smoke Test ===\n");

    UzrsEngineConfig config = {};
    config.tick_rate = 35;

    void* engine = uzrs_engine_create(&config);

    assert(engine != nullptr);

    std::printf(
        "Engine created. Workers: %u\n",
        uzrs_jobs_get_worker_count(engine)
    );

    void* jobA = uzrs_jobs_submit_with_handle(
        engine, 1, TaskA, nullptr
    );

    assert(jobA != nullptr);

    void* jobB = uzrs_jobs_submit_after(
        engine, jobA, 1, TaskB, nullptr
    );

    assert(jobB != nullptr);

    void* jobC = uzrs_jobs_submit_after(
        engine, jobB, 1, TaskC, nullptr
    );

    assert(jobC != nullptr);

    uzrs_job_handle_wait(jobC);

    assert(dependency_counter.load() == 111);

    assert(uzrs_job_handle_is_completed(jobA));
    assert(uzrs_job_handle_is_completed(jobB));
    assert(uzrs_job_handle_is_completed(jobC));

    uzrs_job_handle_destroy(jobA);
    uzrs_job_handle_destroy(jobB);
    uzrs_job_handle_destroy(jobC);

    // --------------------------------------------------------
    // Test 1: Create Job Group
    // --------------------------------------------------------

    std::printf("\n[Test 1] Job Group Creation\n");

    void* group = uzrs_job_group_create();

    assert(group != nullptr);

    assert(uzrs_job_group_get_pending(group) == 0);

    std::printf("Group created successfully.\n");

    // --------------------------------------------------------
    // Test 2: Submit jobs with priorities
    // --------------------------------------------------------

    std::printf("\n[Test 2] Job Submission\n");

    std::atomic<int> counter = 0;

    JobData jobs[] = {
        { &counter, 1 },
        { &counter, 2 },
        { &counter, 3 },
        { &counter, 4 },
        { &counter, 5 }
    };

    bool submitted = true;

    submitted &= uzrs_jobs_submit_to_group(
        engine, group, 0, IncrementJob, &jobs[0]
    );

    submitted &= uzrs_jobs_submit_to_group(
        engine, group, 1, IncrementJob, &jobs[1]
    );

    submitted &= uzrs_jobs_submit_to_group(
        engine, group, 2, IncrementJob, &jobs[2]
    );

    submitted &= uzrs_jobs_submit_to_group(
        engine, group, 0, IncrementJob, &jobs[3]
    );

    submitted &= uzrs_jobs_submit_to_group(
        engine, group, 1, IncrementJob, &jobs[4]
    );

    assert(submitted);

    std::printf(
        "Pending jobs: %llu\n",
        static_cast<unsigned long long>(
            uzrs_job_group_get_pending(group)
        )
    );

    // --------------------------------------------------------
    // Test 3: Wait for group
    // --------------------------------------------------------

    std::printf("\n[Test 3] Waiting for Group\n");

    uzrs_job_group_wait(group);

    assert(uzrs_job_group_get_pending(group) == 0);
    assert(counter.load() == 15);

    std::printf("All jobs completed.\n");
    std::printf("Counter result: %d (expected 15)\n", counter.load());

    // --------------------------------------------------------
    // Test 4: Group isolation
    // --------------------------------------------------------

    std::printf("\n[Test 4] Group Isolation\n");

    void* groupA = uzrs_job_group_create();
    void* groupB = uzrs_job_group_create();

    assert(groupA != nullptr);
    assert(groupB != nullptr);

    std::atomic<int> counterA = 0;
    std::atomic<int> counterB = 0;

    DelayJobData dataA[] = {
        { &counterA, 100 },
        { &counterA, 100 },
        { &counterA, 100 }
    };

    DelayJobData dataB[] = {
        { &counterB, 150 },
        { &counterB, 150 }
    };

    for (auto& data : dataA)
    {
        assert(uzrs_jobs_submit_to_group(
            engine, groupA, 1, DelayJob, &data
        ));
    }

    for (auto& data : dataB)
    {
        assert(uzrs_jobs_submit_to_group(
            engine, groupB, 1, DelayJob, &data
        ));
    }

    uzrs_job_group_wait(groupA);

    assert(uzrs_job_group_get_pending(groupA) == 0);
    assert(counterA.load() == 3);

    std::printf("Group A completed independently.\n");

    uzrs_job_group_wait(groupB);

    assert(uzrs_job_group_get_pending(groupB) == 0);
    assert(counterB.load() == 2);

    std::printf("Group B completed successfully.\n");

    // --------------------------------------------------------
    // Test 5: Destroy groups
    // --------------------------------------------------------

    std::printf("\n[Test 5] Group Destruction\n");

    uzrs_job_group_destroy(group);
    uzrs_job_group_destroy(groupA);
    uzrs_job_group_destroy(groupB);

    std::printf("Groups destroyed successfully.\n");

    // --------------------------------------------------------
    // Test 6: Engine compatibility
    // --------------------------------------------------------

    std::printf("\n[Test 6] Engine Compatibility\n");

    for (int i = 0; i < 100; ++i)
    {
        assert(uzrs_engine_tick(engine));
    }

    assert(uzrs_engine_get_tick_count(engine) == 100);

    std::printf(
        "Engine ticks: %llu\n",
        static_cast<unsigned long long>(
            uzrs_engine_get_tick_count(engine)
        )
    );

    // --------------------------------------------------------
    // Cleanup
    // --------------------------------------------------------

    uzrs_engine_destroy(engine);

    std::printf("\n=== ALL TESTS PASSED ===\n");

    return 0;
}
