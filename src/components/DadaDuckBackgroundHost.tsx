import React, { useEffect, useMemo, useRef, useState } from "react";
import { invokeCmd, isBackendAvailable, subscribeEvent } from "../lib/ipc";
import "../dadaduck/dadaduck.css";
import { FallbackControlBar } from "../dadaduck/components/FallbackControlBar";
import { ProfilesDialog } from "../dadaduck/components/ProfilesDialog";
import { ReceiptDecisionDialog } from "../dadaduck/components/ReceiptDecisionDialog";
import { VerifyIdentityDialog } from "../dadaduck/components/VerifyIdentityDialog";
import type {
  AppSettings,
  FallbackSessionSnapshot,
  LawyerProfile,
  QueueItem,
  QueueSnapshot,
} from "../dadaduck/types";
import { playDuckDeliveryChime } from "../lib/sound";
import { DadaDuckEasterEgg, type DuckDeliveryEvent } from "./DadaDuckEasterEgg";

interface Props {
  profilesModalOpen: boolean;
  onCloseProfilesModal: () => void;
  onRunningCountChange: (count: number) => void;
  onSendDeliveredToPocket: (paths: string[], caseHint?: string) => void;
}

export const DadaDuckBackgroundHost: React.FC<Props> = ({
  profilesModalOpen,
  onCloseProfilesModal,
  onRunningCountChange,
  onSendDeliveredToPocket,
}) => {
  const desktop = isBackendAvailable();
  const [settings, setSettings] = useState<AppSettings | null>(null);
  const [snapshot, setSnapshot] = useState<QueueSnapshot | null>(null);
  const [fallbackSession, setFallbackSession] = useState<FallbackSessionSnapshot | null>(null);
  const [supportsEmbeddedFallback, setSupportsEmbeddedFallback] = useState(false);

  const [verifyTargetId, setVerifyTargetId] = useState<string | null>(null);
  const [dismissedVerifyIds, setDismissedVerifyIds] = useState<Record<string, boolean>>({});
  const [verifyMethod, setVerifyMethod] = useState<"sjhm" | "zjhm">("sjhm");
  const [verifyTail, setVerifyTail] = useState("");
  const [verifyProfileSearch, setVerifyProfileSearch] = useState("");
  const [verifyError, setVerifyError] = useState<string | null>(null);
  const [verifySubmitting, setVerifySubmitting] = useState(false);

  // Presets dialog state
  const [profileSearch, setProfileSearch] = useState("");
  const [profileName, setProfileName] = useState("");
  const [profileMobile4, setProfileMobile4] = useState("");
  const [profileId4, setProfileId4] = useState("");
  const [profileError, setProfileError] = useState<string | null>(null);
  const [showBulkImport, setShowBulkImport] = useState(false);
  const [bulkProfilesText, setBulkProfilesText] = useState("");
  const profileNameInputRef = useRef<HTMLInputElement | null>(null);

  // Celebratory Easter egg delivery banner
  const [deliveryEgg, setDeliveryEgg] = useState<DuckDeliveryEvent | null>(null);
  const initializedRef = useRef(false);
  const seenCompletedRef = useRef<Set<string>>(new Set());

  useEffect(() => {
    if (!desktop) return;
    let alive = true;

    const handleSnapshot = (snap: QueueSnapshot, initialLoad: boolean) => {
      if (!alive) return;
      setSnapshot(snap);
      const activeCount = snap.items.filter(
        (i) =>
          i.status === "pending" ||
          i.status === "running" ||
          i.status === "needs_identity"
      ).length;
      onRunningCountChange(activeCount);

      if (initialLoad && !initializedRef.current) {
        initializedRef.current = true;
        for (const item of snap.items) {
          if (item.status === "completed" || item.status === "partial") {
            seenCompletedRef.current.add(item.id);
          }
        }
        return;
      }

      // Detect newly finished downloads -> pop DadaDuck Easter egg!
      for (const item of snap.items) {
        if (
          (item.status === "completed" || item.status === "partial") &&
          !seenCompletedRef.current.has(item.id)
        ) {
          seenCompletedRef.current.add(item.id);
          const validDocs = item.documents.filter(
            (d) =>
              d.savedPath &&
              d.saveStatus !== "save_failed" &&
              d.saveStatus !== "missing"
          );
          if (validDocs.length > 0) {
            playDuckDeliveryChime();
            setDeliveryEgg({
              id: `${item.id}-${Date.now()}`,
              taskId: item.id,
              caseNumber: item.caseNumber,
              courtName: item.courtName,
              docCount: validDocs.length,
              savedPaths: validDocs.map((d) => d.savedPath),
              fileNames: validDocs.map((d) => d.fileName || d.rawTitle),
            });
          }
        }
      }

      // Surface VerifyIdentityDialog automatically if an active SMS pauses for auth
      const pendingVerify = snap.items.find(
        (i) => i.status === "needs_identity" && !dismissedVerifyIds[i.id]
      );
      if (pendingVerify) {
        setVerifyTargetId((cur) => cur || pendingVerify.id);
      } else {
        setVerifyTargetId(null);
      }
    };

    invokeCmd<AppSettings>("dadaduck_get_settings")
      .then((s) => alive && setSettings(s))
      .catch(() => {});
    invokeCmd<boolean>("dadaduck_supports_embedded_fallback")
      .then((ok) => alive && setSupportsEmbeddedFallback(ok))
      .catch(() => {});
    invokeCmd<FallbackSessionSnapshot | null>("dadaduck_get_fallback_session")
      .then((fb) => alive && setFallbackSession(fb))
      .catch(() => {});
    invokeCmd<QueueSnapshot>("dadaduck_get_queue_snapshot")
      .then((snap) => handleSnapshot(snap, true))
      .catch(() => {});

    const unlistenQueue = subscribeEvent<QueueSnapshot>("dadaduck-queue-updated", (payload) => {
      handleSnapshot(payload, false);
    });
    const unlistenFallback = subscribeEvent<FallbackSessionSnapshot | null>(
      "dadaduck-fallback-updated",
      (payload) => {
        if (alive) setFallbackSession(payload);
      }
    );

    return () => {
      alive = false;
      unlistenQueue.then((fn) => fn()).catch(() => {});
      unlistenFallback.then((fn) => fn()).catch(() => {});
    };
  }, [desktop, onRunningCountChange, dismissedVerifyIds]);

  const verifyTarget: QueueItem | null = useMemo(
    () =>
      snapshot?.items.find(
        (i) => i.id === verifyTargetId && i.status === "needs_identity"
      ) ?? null,
    [snapshot, verifyTargetId]
  );

  const filteredProfiles: LawyerProfile[] = useMemo(() => {
    const q = (profilesModalOpen ? profileSearch : verifyProfileSearch).trim().toLowerCase();
    const list = settings?.profiles ?? [];
    if (!q) return list;
    return list.filter(
      (p) =>
        p.name.toLowerCase().includes(q) ||
        p.mobileLast4.includes(q) ||
        (p.idLast4 ?? "").toLowerCase().includes(q)
    );
  }, [settings, profilesModalOpen, profileSearch, verifyProfileSearch]);

  const handleSubmitVerify = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!verifyTarget || verifySubmitting) return;
    const cleaned = verifyTail.trim().toUpperCase();
    if (cleaned.length !== 4) {
      setVerifyError("请输入准确的 4 位手机尾号或证件尾号");
      return;
    }
    setVerifySubmitting(true);
    setVerifyError(null);
    try {
      await invokeCmd("dadaduck_submit_identity", {
        taskId: verifyTarget.id,
        method: verifyMethod,
        tail: cleaned,
      });
      setVerifyTail("");
      setVerifyTargetId(null);
    } catch (err) {
      setVerifyError(String(err));
    } finally {
      setVerifySubmitting(false);
    }
  };

  const handleSaveProfile = async (e: React.FormEvent) => {
    e.preventDefault();
    setProfileError(null);
    try {
      const updated = await invokeCmd<AppSettings>("dadaduck_save_lawyer_profile", {
        name: profileName,
        mobileLast4: profileMobile4,
        idLast4: profileId4.trim() || null,
      });
      setSettings(updated);
      setProfileName("");
      setProfileMobile4("");
      setProfileId4("");
    } catch (err) {
      setProfileError(String(err));
    }
  };

  const handleBulkImport = async () => {
    setProfileError(null);
    try {
      const [updated] = await invokeCmd<[AppSettings, number]>(
        "dadaduck_batch_save_lawyer_profiles",
        { rawText: bulkProfilesText }
      );
      setSettings(updated);
      setBulkProfilesText("");
      setShowBulkImport(false);
    } catch (err) {
      setProfileError(String(err));
    }
  };

  const hasInteractiveDuckUi =
    Boolean(verifyTarget) ||
    Boolean(snapshot?.receiptPrompt) ||
    Boolean(fallbackSession) ||
    Boolean(profilesModalOpen && settings);

  return (
    <>
      <DadaDuckEasterEgg
        delivery={deliveryEgg}
        onDismiss={() => setDeliveryEgg(null)}
        onSendToPocket={onSendDeliveredToPocket}
        onOpenOutputDir={() => void invokeCmd("dadaduck_open_output_dir").catch(() => {})}
      />

      {hasInteractiveDuckUi && (
        <div className="dadaduck-scope">
          {fallbackSession && (
            <div style={{ position: "fixed", left: "50%", bottom: 18, transform: "translateX(-50%)", zIndex: 112, width: "min(760px, 94vw)" }}>
              <FallbackControlBar
                session={fallbackSession}
                onFillCode={(code) =>
                  void invokeCmd("dadaduck_fill_fallback_code", { code }).catch(() => {})
                }
                onScanDocs={() =>
                  void invokeCmd("dadaduck_scan_fallback_documents").catch(() => {})
                }
                onFocusWindow={() =>
                  void invokeCmd("dadaduck_focus_fallback_window").catch(() => {})
                }
                onCloseWindow={() =>
                  void invokeCmd("dadaduck_close_fallback_window").catch(() => {})
                }
              />
            </div>
          )}

          {verifyTarget && (
            <VerifyIdentityDialog
              verifyTarget={verifyTarget}
              settings={settings}
              verifyMethod={verifyMethod}
              verifyTail={verifyTail}
              verifyProfileSearch={verifyProfileSearch}
              verifyError={verifyError}
              verifySubmitting={verifySubmitting}
              filteredVerifyProfiles={filteredProfiles}
              onMethodChange={setVerifyMethod}
              onTailChange={setVerifyTail}
              onProfileSearchChange={setVerifyProfileSearch}
              onSubmit={handleSubmitVerify}
              supportsEmbeddedFallback={supportsEmbeddedFallback}
              onOpenFallback={(taskId) =>
                void invokeCmd("dadaduck_open_fallback_browser", { taskId }).catch(() => {})
              }
              onOpenBrowser={(url) =>
                void invokeCmd("dadaduck_open_external_url", { url }).catch(() => {})
              }
              onClose={() => {
                setDismissedVerifyIds((p) => ({ ...p, [verifyTarget.id]: true }));
                setVerifyTargetId(null);
              }}
            />
          )}

          {snapshot?.receiptPrompt && (
            <ReceiptDecisionDialog
              prompt={snapshot.receiptPrompt}
              onDecide={async (submit, remember) => {
                const updated = await invokeCmd<AppSettings>("dadaduck_respond_to_receipt", {
                  promptId: snapshot.receiptPrompt!.id,
                  submit,
                  remember,
                });
                setSettings(updated);
              }}
            />
          )}

          {profilesModalOpen && settings && (
            <ProfilesDialog
              settings={settings}
              desktop={desktop}
              profileSearch={profileSearch}
              filteredProfiles={filteredProfiles}
              profileName={profileName}
              profileMobile4={profileMobile4}
              profileId4={profileId4}
              profileError={profileError}
              showBulkImport={showBulkImport}
              bulkProfilesText={bulkProfilesText}
              profileNameInputRef={profileNameInputRef}
              onSearchChange={setProfileSearch}
              onNameChange={setProfileName}
              onMobile4Change={setProfileMobile4}
              onId4Change={setProfileId4}
              onToggleBulkImport={() => setShowBulkImport((v) => !v)}
              onBulkTextChange={setBulkProfilesText}
              onSaveProfile={handleSaveProfile}
              onBulkImport={handleBulkImport}
              onDeleteProfile={(profileId) =>
                void invokeCmd<AppSettings>("dadaduck_delete_lawyer_profile", { profileId })
                  .then(setSettings)
                  .catch(() => {})
              }
              onClose={onCloseProfilesModal}
            />
          )}
        </div>
      )}
    </>
  );
};
