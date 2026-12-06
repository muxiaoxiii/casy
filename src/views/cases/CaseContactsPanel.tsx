import React, { useCallback, useEffect, useMemo, useState } from "react";
import {
  Building2,
  Check,
  Copy,
  Edit3,
  Phone,
  Plus,
  Trash2,
  UserPlus,
  X,
} from "lucide-react";
import { CustomSelect } from "../../components/ui/Primitives";
import { api } from "../../lib/ipc";
import type { ContactRecord } from "../../lib/types";

interface Props {
  matterCode: string;
  onMutated: () => void;
  onTriggerSeal: (title: string, subtitle?: string, tone?: "oxblood" | "gold") => void;
}

const CONTACT_ROLES = [
  "法官/合议庭",
  "审查员",
  "客户对接人",
  "对方代理人",
  "鉴定/翻译/专家",
] as const;

export const CaseContactsPanel: React.FC<Props> = ({
  matterCode,
  onMutated,
  onTriggerSeal,
}) => {
  const [contacts, setContacts] = useState<ContactRecord[]>([]);
  const [loading, setLoading] = useState(false);
  const [roleFilter, setRoleFilter] = useState<string>("全部");
  const [copiedId, setCopiedId] = useState<number | null>(null);

  // Form state
  const [editingId, setEditingId] = useState<number | null>(null);
  const [formOpen, setFormOpen] = useState(false);
  const [name, setName] = useState("");
  const [role, setRole] = useState<string>("法官/合议庭");
  const [organization, setOrganization] = useState("");
  const [contactInfo, setContactInfo] = useState("");
  const [notes, setNotes] = useState("");
  const [saving, setSaving] = useState(false);
  const [confirmDeleteId, setConfirmDeleteId] = useState<number | null>(null);

  const loadContacts = useCallback(async () => {
    setLoading(true);
    try {
      const rows = await api.listContacts(matterCode);
      setContacts(rows);
    } catch {
      setContacts([]);
    } finally {
      setLoading(false);
    }
  }, [matterCode]);

  useEffect(() => {
    void loadContacts();
    setFormOpen(false);
    setEditingId(null);
    setConfirmDeleteId(null);
  }, [loadContacts]);

  const resetForm = () => {
    setEditingId(null);
    setName("");
    setRole("法官/合议庭");
    setOrganization("");
    setContactInfo("");
    setNotes("");
    setFormOpen(false);
  };

  const openEdit = (c: ContactRecord) => {
    setEditingId(c.id);
    setName(c.name);
    setRole(c.role || "法官/合议庭");
    setOrganization(c.organization);
    setContactInfo(c.contactInfo);
    setNotes(c.notes);
    setFormOpen(true);
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!name.trim() || saving) return;
    setSaving(true);
    try {
      const existing = editingId ? contacts.find((c) => c.id === editingId) : undefined;
      const mergedMatters = Array.from(
        new Set([...(existing?.matterCodes ?? []), matterCode])
      );
      await api.upsertContact({
        id: editingId,
        name: name.trim(),
        role,
        organization: organization.trim(),
        contactInfo: contactInfo.trim(),
        notes: notes.trim(),
        matterCodes: mergedMatters,
      });
      await loadContacts();
      onMutated();
      onTriggerSeal(editingId ? "联系人信息已更新" : "已添加本案干系人", `${role} · ${name.trim()}`, "gold");
      resetForm();
    } catch (err) {
      onTriggerSeal("保存联系人失败", String(err), "oxblood");
    } finally {
      setSaving(false);
    }
  };

  const handleDelete = async (c: ContactRecord) => {
    try {
      await api.deleteContact(c.id);
      setConfirmDeleteId(null);
      await loadContacts();
      onMutated();
      onTriggerSeal("已删除联系人", c.name, "oxblood");
    } catch (err) {
      onTriggerSeal("删除失败", String(err), "oxblood");
    }
  };

  const handleCopy = async (c: ContactRecord) => {
    const txt = c.contactInfo || c.name;
    try {
      await navigator.clipboard.writeText(txt);
      setCopiedId(c.id);
      window.setTimeout(() => setCopiedId((cur) => (cur === c.id ? null : cur)), 1600);
    } catch {
      // ignore clipboard errors
    }
  };

  const filtered = useMemo(() => {
    if (roleFilter === "全部") return contacts;
    return contacts.filter((c) => c.role === roleFilter);
  }, [contacts, roleFilter]);

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 12 }}>
      {/* Header + Add CTA */}
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
        <div style={{ display: "flex", gap: 4, flexWrap: "wrap" }}>
          {(["全部", ...CONTACT_ROLES] as const).map((r) => (
            <button
              key={r}
              type="button"
              className={roleFilter === r ? "pill-btn is-active" : "pill-btn"}
              style={{ fontSize: 11.5, padding: "2px 9px" }}
              onClick={() => setRoleFilter(r)}
            >
              {r}
            </button>
          ))}
        </div>
        <button
          type="button"
          className="btn-primary"
          style={{ fontSize: 12 }}
          onClick={() => {
            if (formOpen && !editingId) {
              resetForm();
            } else {
              resetForm();
              setFormOpen(true);
            }
          }}
        >
          <UserPlus size={13} /> 新增干系人
        </button>
      </div>

      {/* Add/Edit Inline Form */}
      {formOpen && (
        <form
          onSubmit={handleSubmit}
          className="ui-panel-subtle"
          style={{
            padding: 12,
            border: "1px solid var(--c-primary)",
            display: "flex",
            flexDirection: "column",
            gap: 10,
          }}
        >
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
            <strong style={{ fontSize: 12.5, color: "var(--c-primary)" }}>
              {editingId ? "编辑干系人信息" : `新增「${matterCode}」干系人`}
            </strong>
            <button type="button" className="btn-ghost" style={{ padding: 2 }} onClick={resetForm}>
              <X size={13} />
            </button>
          </div>
          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr", gap: 8 }}>
            <div>
              <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3 }}>姓名 / 称谓 *</div>
              <input
                className="input-token"
                style={{ width: "100%", fontSize: 12.5 }}
                value={name}
                onChange={(e) => setName(e.target.value)}
                placeholder="例如：杨书记员"
                required
              />
            </div>
            <div>
              <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3 }}>角色分组</div>
              <CustomSelect
                compact
                width="100%"
                value={role}
                onChange={setRole}
                options={CONTACT_ROLES.map((r) => ({ value: r, label: r }))}
              />
            </div>
            <div>
              <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3 }}>所属机构 / 院厅</div>
              <input
                className="input-token"
                style={{ width: "100%", fontSize: 12.5 }}
                value={organization}
                onChange={(e) => setOrganization(e.target.value)}
                placeholder="例如：最高院知产庭"
              />
            </div>
          </div>
          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 8 }}>
            <div>
              <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3 }}>电话 / 邮箱 / 地址</div>
              <input
                className="input-token font-mono-code"
                style={{ width: "100%", fontSize: 12.5 }}
                value={contactInfo}
                onChange={(e) => setContactInfo(e.target.value)}
                placeholder="座机、分机号或联系邮箱"
              />
            </div>
            <div>
              <div style={{ fontSize: 11, color: "var(--c-text-secondary)", marginBottom: 3 }}>接待时间 / 备注</div>
              <input
                className="input-token"
                style={{ width: "100%", fontSize: 12.5 }}
                value={notes}
                onChange={(e) => setNotes(e.target.value)}
                placeholder="如：周二/周四下午接听电话"
              />
            </div>
          </div>
          <div style={{ display: "flex", justifyContent: "flex-end", gap: 8 }}>
            <button type="button" className="btn-secondary" style={{ fontSize: 12 }} onClick={resetForm}>
              取消
            </button>
            <button type="submit" className="btn-primary" style={{ fontSize: 12 }} disabled={saving || !name.trim()}>
              <Plus size={12} /> {saving ? "保存中..." : editingId ? "保存更新" : "写入通讯录"}
            </button>
          </div>
        </form>
      )}

      {/* Contacts Directory Cards */}
      {loading && contacts.length === 0 ? (
        <div style={{ padding: 24, textAlign: "center", fontSize: 12.5, color: "var(--c-text-secondary)" }}>
          正在读取本案通讯录…
        </div>
      ) : filtered.length === 0 ? (
        <div className="ui-panel-subtle" style={{ padding: 24, textAlign: "center", fontSize: 12.5, color: "var(--c-text-secondary)" }}>
          暂无匹配角色的干系人记录，点击右上角「新增干系人」录入合议庭、审查员或客户对接人。
        </div>
      ) : (
        <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fill, minmax(260px, 1fr))", gap: 10 }}>
          {filtered.map((c) => (
            <div
              key={c.id}
              className="ui-card"
              style={{
                padding: 12,
                display: "flex",
                flexDirection: "column",
                gap: 6,
                background: "var(--c-bg-page)",
              }}
            >
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "flex-start", gap: 8 }}>
                <div>
                  <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                    <strong style={{ fontSize: 13.5, color: "var(--c-text-heading)" }}>{c.name}</strong>
                    <span className="dl-chip dl-chip--r2" style={{ fontSize: 10.5, padding: "0 6px" }}>
                      {c.role}
                    </span>
                  </div>
                  {c.organization && (
                    <div style={{ fontSize: 12, color: "var(--c-text-secondary)", marginTop: 3, display: "flex", alignItems: "center", gap: 4 }}>
                      <Building2 size={11} /> {c.organization}
                    </div>
                  )}
                </div>
                <div style={{ display: "flex", gap: 4, alignItems: "center" }}>
                  <button type="button" className="btn-ghost" style={{ padding: 4 }} title="编辑" onClick={() => openEdit(c)}>
                    <Edit3 size={12} />
                  </button>
                  {confirmDeleteId === c.id ? (
                    <>
                      <button
                        type="button"
                        className="btn-primary"
                        style={{ padding: "2px 7px", fontSize: 10.5, background: "var(--c-danger)", borderColor: "var(--c-danger)" }}
                        onClick={() => void handleDelete(c)}
                      >
                        确认删除
                      </button>
                      <button
                        type="button"
                        className="btn-ghost"
                        style={{ padding: "2px 5px", fontSize: 10.5 }}
                        onClick={() => setConfirmDeleteId(null)}
                      >
                        取消
                      </button>
                    </>
                  ) : (
                    <button
                      type="button"
                      className="btn-ghost"
                      style={{ padding: 4, color: "var(--c-danger)" }}
                      title="删除联系人"
                      onClick={() => setConfirmDeleteId(c.id)}
                    >
                      <Trash2 size={12} />
                    </button>
                  )}
                </div>
              </div>

              {c.contactInfo && (
                <div
                  style={{
                    display: "flex",
                    alignItems: "center",
                    justifyContent: "space-between",
                    gap: 6,
                    padding: "5px 8px",
                    borderRadius: 6,
                    background: "var(--c-bg-subtle)",
                    fontSize: 12,
                  }}
                >
                  <span className="font-mono-code" style={{ display: "inline-flex", alignItems: "center", gap: 5, minWidth: 0, wordBreak: "break-all" }}>
                    <Phone size={11} /> {c.contactInfo}
                  </span>
                  <button
                    type="button"
                    className="btn-ghost"
                    style={{ fontSize: 10.5, padding: "2px 5px", flexShrink: 0 }}
                    onClick={() => void handleCopy(c)}
                    title="复制联系方式"
                  >
                    {copiedId === c.id ? <Check size={11} style={{ color: "var(--c-success)" }} /> : <Copy size={11} />}
                  </button>
                </div>
              )}

              {c.notes && (
                <div style={{ fontSize: 11.5, color: "var(--c-text-secondary)", lineHeight: 1.45 }}>
                  {c.notes}
                </div>
              )}
            </div>
          ))}
        </div>
      )}
    </div>
  );
};
