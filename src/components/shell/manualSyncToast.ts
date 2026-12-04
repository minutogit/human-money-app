import type { TFunction } from 'i18next';
import { marketService } from '../../services/marketService';
import { postService } from '../../services/postService';
import { showTransientSyncToast } from '../../utils/syncEvents';

/**
 * Triggers market and inbox channel sync and surfaces unified transient toast feedback.
 */
export async function runManualSyncChannelsWithFeedback(t: TFunction): Promise<void> {
    const [mktRes, postRes] = await Promise.allSettled([
        marketService.syncMarketChannels(),
        postService.syncPostChannels(),
    ]);
    const mkt = mktRes.status === 'fulfilled' ? mktRes.value : null;
    const post = postRes.status === 'fulfilled' ? postRes.value : null;
    const hasUpdates =
        (mkt?.importedCards ?? 0) > 0 ||
        (mkt?.newAds ?? 0) > 0 ||
        (post?.importedPayments ?? 0) > 0 ||
        (post?.newMessageThreads ?? 0) > 0 ||
        (post?.newThreadMessages ?? 0) > 0 ||
        (post?.newWotHandshakes ?? 0) > 0 ||
        (post?.importedWotLists ?? 0) > 0 ||
        (post?.newSignRequests ?? 0) > 0 ||
        (post?.importedSignatures ?? 0) > 0;
    const allFailed = mktRes.status === 'rejected' && postRes.status === 'rejected';
    const allErrors = [...(mkt?.errors ?? []), ...(post?.errors ?? [])];
    const hasQuotaExceeded = allErrors.some(
        (e) => /\b507\b|quota exceeded|insufficient storage/i.test(e),
    );
    const hasPartialErrors =
        mktRes.status === 'rejected' ||
        postRes.status === 'rejected' ||
        allErrors.length > 0;

    if (hasQuotaExceeded && !hasUpdates) {
        showTransientSyncToast({
            message: t(
                'common.syncQuotaExceededToast',
                'Sync-Speicher voll – bitte weiteren Gemeinschaftsserver einrichten.',
            ),
            variant: 'error',
        });
    } else if (allFailed || (!hasUpdates && hasPartialErrors)) {
        showTransientSyncToast({
            message: t(
                'common.syncErrorToast',
                'Abruf fehlgeschlagen – offline oder Sync-Dienst nicht erreichbar.',
            ),
            variant: 'error',
        });
    } else if (!hasUpdates) {
        showTransientSyncToast({
            message: t('common.syncUpToDateToast', 'Alles aktuell – keine neuen Einträge.'),
            variant: 'info',
        });
    }
}
