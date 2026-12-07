package app.minternet.browser;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;

public final class AndroidUpdateResult extends BroadcastReceiver {
    @Override public void onReceive(Context context, Intent intent) {
        AndroidUpdater.result(context, intent);
    }
}
