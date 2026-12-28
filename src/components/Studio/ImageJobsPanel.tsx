import { useEffect, useState } from "react";
import { studioClient, type VideoJob } from "../../lib/studioClient";
import { useT, shownError } from "../../lib/i18n";
import "../../lib/i18n/settingsTexts";
import { wordFor } from "../../lib/i18n/words";

/** Recovery reads the backend journal, including work accepted by an earlier webview. */
export function ImageJobsPanel() {
  const { t } = useT();
  const [jobs, setJobs] = useState<VideoJob[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  useEffect(() => {
    let disposed = false;
    let timer: ReturnType<typeof setTimeout>;
    const refresh = async () => {
      try {
        const records = await studioClient.imageJobs();
        if (!disposed) { setJobs(records); setError(null); }
      } catch (cause) {
        if (!disposed) setError(String(cause));
      } finally {
        if (!disposed) timer = setTimeout(() => void refresh(), 1500);
      }
    };
    void refresh();
    return () => { disposed = true; clearTimeout(timer); };
  }, []);
  const act = async (job: VideoJob, retry: boolean) => {
    setBusy(job.id);
    try {
      if (retry) await studioClient.videoResume(job.id);
      else await studioClient.videoCancel(job.id);
      setJobs(await studioClient.imageJobs());
      setError(null);
    } catch (cause) { setError(String(cause)); }
    finally { setBusy(null); }
  };
  if (!jobs.length && !error) return null;
  return <section aria-label={t("ImageJobsPanel.savedImageJobs")} className="p-3 text-xs">
    <h3 className="font-semibold">{t("ImageJobsPanel.imageJobs")}</h3>
    {error && <p role="alert">{shownError(error)}</p>}
    {jobs.map(job => <div key={job.id} className="flex items-center gap-3 py-1">
      <span className="min-w-0 flex-1 truncate">{job.prompt}</span>
      <span>{wordFor(job.status)}</span>
      {job.error && <span role="status">{shownError(job.error)}</span>}
      {(job.status === "failed" || job.status === "interrupted") &&
        <button disabled={busy !== null} onClick={() => void act(job, true)}>{t("ImageJobsPanel.retrySavedRequest")}</button>}
      {(job.status === "queued" || job.status === "running") &&
        <button disabled={busy !== null} onClick={() => void act(job, false)}>{t("ImageJobsPanel.cancel")}</button>}
    </div>)}
  </section>;
}
