package app.minternet.browser;

import android.app.job.JobInfo;
import android.app.job.JobParameters;
import android.app.job.JobScheduler;
import android.app.job.JobService;
import android.content.ComponentName;
import android.content.Context;
import android.os.Build;

public final class AndroidUpdateJob extends JobService {
    private final java.util.concurrent.ConcurrentHashMap<Integer, java.util.concurrent.atomic.AtomicBoolean> running =
            new java.util.concurrent.ConcurrentHashMap<>();
    private static final int PERIODIC = 7334;
    private static final int AFTER_CLOSE = 7335;
    static void schedule(Context c, boolean afterClose) {
        if (Build.VERSION.SDK_INT < 31) return;
        // Private browser processes only ask system scheduling, never run the updater.
        JobScheduler scheduler = c.getSystemService(JobScheduler.class);
        int id = afterClose ? AFTER_CLOSE : PERIODIC;
        if (scheduler.getPendingJob(id) != null) return;
        JobInfo.Builder builder = new JobInfo.Builder(id, new ComponentName(c, AndroidUpdateJob.class))
                .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY);
        if (afterClose) builder.setMinimumLatency(10_000);
        else builder.setPersisted(true).setPeriodic(15 * 60_000);
        scheduler.schedule(builder.build());
    }

    @Override public boolean onStartJob(JobParameters params) {
        int id = params.getJobId();
        java.util.concurrent.atomic.AtomicBoolean alive = new java.util.concurrent.atomic.AtomicBoolean(true);
        running.put(id, alive);
        AndroidUpdater.check(getApplicationContext(), alive::get, () -> {
            if (running.remove(id, alive) && alive.get()) jobFinished(params, false);
        });
        return true;
    }

    @Override public boolean onStopJob(JobParameters params) {
        java.util.concurrent.atomic.AtomicBoolean alive = running.remove(params.getJobId());
        if (alive != null) alive.set(false);
        return true;
    }
}
