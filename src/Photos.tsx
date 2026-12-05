import { useCallback, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import Cropper, { type Area } from "react-easy-crop";
import { ArrowLeft, ArrowRight, Camera, CheckCircle2, Clock, Crop, RotateCcw, RotateCw, Star, Trash2, Upload } from "lucide-react";
import { api, del, put, type Photo } from "./api";
import { Badge, Button, Modal, Notice, errText, useToast } from "./ui";

const isHeic = (f: File) => /hei[cf]$/i.test(f.type) || /\.hei[cf]$/i.test(f.name);

/** iPhone HEIC pictures become JPEG in the browser (the server and website need JPEG/PNG/WebP). */
export async function toUploadable(f: File): Promise<Blob> {
  if (!isHeic(f)) return f;
  const { default: heic2any } = await import("heic2any");
  const out = await heic2any({ blob: f, toType: "image/jpeg", quality: 0.92 });
  return Array.isArray(out) ? out[0] : out;
}

export function PhotoManager({ vehicleId, photos, canEdit }: { vehicleId: string; photos: Photo[]; canEdit: boolean }) {
  const qc = useQueryClient();
  const toast = useToast();
  const [progress, setProgress] = useState<string | null>(null);
  const [editing, setEditing] = useState<Photo | null>(null);
  const refresh = () => qc.invalidateQueries({ queryKey: ["vehicle", vehicleId] });

  const upload = async (files: FileList | null) => {
    if (!files?.length) return;
    const list = [...files];
    const errors: string[] = [];
    for (let i = 0; i < list.length; i++) {
      setProgress(`Uploading ${i + 1} of ${list.length}…`);
      try {
        const fd = new FormData();
        const blob = await toUploadable(list[i]);
        fd.append("file", blob, list[i].name.replace(/\.hei[cf]$/i, ".jpg"));
        const r = await api<{ errors: string[] }>(`/api/vehicles/${vehicleId}/photos`, { form: fd });
        errors.push(...r.errors);
      } catch (e) {
        errors.push(`${list[i].name}: ${errText(e)}`);
      }
    }
    setProgress(null);
    refresh();
    if (errors.length) toast(errors.join(" "), "danger");
    else toast(`${list.length} photo${list.length === 1 ? "" : "s"} added`);
  };

  const order = async (ids: string[]) => {
    try {
      await put(`/api/vehicles/${vehicleId}/photos/order`, ids);
      refresh();
    } catch (e) {
      toast(errText(e), "danger");
    }
  };
  const move = (i: number, d: number) => {
    const ids = photos.map((p) => p.id);
    const j = i + d;
    if (j < 0 || j >= ids.length) return;
    [ids[i], ids[j]] = [ids[j], ids[i]];
    void order(ids);
  };
  const makeMain = (i: number) => {
    const ids = photos.map((p) => p.id);
    const [p] = ids.splice(i, 1);
    void order([p, ...ids]);
  };
  /** A quarter turn. The crop is a 4:3 box in the old direction, so it's cleared. */
  const turn = async (p: Photo, by: number) => {
    try {
      await put(`/api/photos/${p.id}`, { rotation: (p.rotation + by + 360) % 360, crop: null });
      refresh();
    } catch (e) {
      toast(errText(e), "danger");
    }
  };
  const remove = async (p: Photo) => {
    if (!confirm("Delete this photo? It's also removed from Google Drive and the website.")) return;
    try {
      await del(`/api/photos/${p.id}`);
      refresh();
    } catch (e) {
      toast(errText(e), "danger");
    }
  };

  return (
    <div>
      {canEdit && (
        <div className="mb-3 flex flex-wrap items-center gap-2">
          <label className="inline-flex h-10 cursor-pointer items-center gap-1.5 rounded-lg bg-accent px-3.5 font-medium text-accent-fg hover:brightness-110">
            <Camera className="size-4" /> Take photos
            <input type="file" accept="image/*" capture="environment" multiple className="sr-only" onChange={(e) => (void upload(e.target.files), (e.target.value = ""))} />
          </label>
          <label className="inline-flex h-10 cursor-pointer items-center gap-1.5 rounded-lg border border-border-strong bg-panel px-3.5 font-medium hover:bg-hover">
            <Upload className="size-4" /> Choose files
            <input type="file" accept="image/*,.heic,.heif" multiple className="sr-only" onChange={(e) => (void upload(e.target.files), (e.target.value = ""))} />
          </label>
          {progress && <span className="text-text-2">{progress}</span>}
        </div>
      )}
      {photos.length === 0 ? (
        <Notice tone="warn">No photos yet. The first photo is the main one on the website.</Notice>
      ) : (
        <ul className="grid grid-cols-2 gap-3 sm:grid-cols-3 xl:grid-cols-4">
          {photos.map((p, i) => (
            <li key={p.id} className="overflow-hidden rounded-lg border border-border bg-panel-2">
              <div className="relative">
                <img src={`/api/photos/${p.id}/web?v=${encodeURIComponent(p.created_at + p.rotation + JSON.stringify(p.crop))}`} alt={`Photo ${i + 1}`} loading="lazy" className="aspect-[4/3] w-full object-cover" />
                <div className="absolute top-1.5 left-1.5 flex gap-1">
                  {i === 0 && (
                    <Badge tone="accent">
                      <Star className="size-3" /> Main
                    </Badge>
                  )}
                  {p.url_verified_at ? (
                    <span title="Online and checked">
                      <Badge tone="green">
                        <CheckCircle2 className="size-3" /> Online
                      </Badge>
                    </span>
                  ) : (
                    <span title="Waiting to upload to Google Drive">
                      <Badge tone="amber">
                        <Clock className="size-3" /> Uploading
                      </Badge>
                    </span>
                  )}
                </div>
              </div>
              {canEdit && (
                <div className="flex flex-wrap justify-between gap-1 p-1.5">
                  <div className="flex gap-1">
                    <Button size="sm" variant="ghost" aria-label="Move earlier" disabled={i === 0} onClick={() => move(i, -1)}>
                      <ArrowLeft className="size-4" />
                    </Button>
                    <Button size="sm" variant="ghost" aria-label="Move later" disabled={i === photos.length - 1} onClick={() => move(i, 1)}>
                      <ArrowRight className="size-4" />
                    </Button>
                    {i > 0 && (
                      <Button size="sm" variant="ghost" aria-label="Make main photo" onClick={() => makeMain(i)}>
                        <Star className="size-4" />
                      </Button>
                    )}
                  </div>
                  <div className="flex gap-1">
                    <Button size="sm" variant="ghost" aria-label="Rotate left" title={p.crop ? "Rotate left (clears the crop)" : "Rotate left"} onClick={() => turn(p, -90)}>
                      <RotateCcw className="size-4" />
                    </Button>
                    <Button size="sm" variant="ghost" aria-label="Rotate right" title={p.crop ? "Rotate right (clears the crop)" : "Rotate right"} onClick={() => turn(p, 90)}>
                      <RotateCw className="size-4" />
                    </Button>
                    <Button size="sm" variant="ghost" aria-label="Rotate and crop" onClick={() => setEditing(p)}>
                      <Crop className="size-4" />
                    </Button>
                    <Button size="sm" variant="ghost" aria-label="Delete photo" onClick={() => remove(p)}>
                      <Trash2 className="size-4 text-danger" />
                    </Button>
                  </div>
                </div>
              )}
            </li>
          ))}
        </ul>
      )}
      {photos.length > 20 && <p className="mt-2 text-[12px] text-text-3">The website sheet gets the first 20 photos.</p>}
      {editing && <PhotoEditor photo={editing} onClose={() => setEditing(null)} onSaved={refresh} />}
    </div>
  );
}

function PhotoEditor({ photo, onClose, onSaved }: { photo: Photo; onClose: () => void; onSaved: () => void }) {
  const toast = useToast();
  const [rotation, setRotation] = useState(photo.rotation);
  const [crop, setCrop] = useState({ x: 0, y: 0 });
  const [zoom, setZoom] = useState(1);
  const [area, setArea] = useState<Area | null>(null);
  const [busy, setBusy] = useState(false);
  const onDone = useCallback((a: Area) => setArea(a), []);
  const save = async (reset = false) => {
    setBusy(true);
    try {
      const c = !reset && area && (area.width < 99.5 || area.height < 99.5) ? { x: area.x / 100, y: area.y / 100, w: area.width / 100, h: area.height / 100 } : null;
      await put(`/api/photos/${photo.id}`, { rotation: reset ? 0 : rotation, crop: c });
      onSaved();
      onClose();
    } catch (e) {
      toast(errText(e), "danger");
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal
      open
      wide
      title="Rotate and crop"
      onClose={onClose}
      footer={
        <>
          <Button variant="ghost" onClick={() => save(true)} busy={busy}>
            Reset to original
          </Button>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" busy={busy} onClick={() => save()}>
            Save
          </Button>
        </>
      }
    >
      <p className="mb-2 text-text-2">The original is kept; the website copy is made again from it.</p>
      <div className="relative h-[55vh] rounded-lg bg-black">
        <Cropper image={`/api/photos/${photo.id}/original`} crop={crop} zoom={zoom} rotation={rotation} aspect={4 / 3} onCropChange={setCrop} onZoomChange={setZoom} onCropComplete={onDone} />
      </div>
      <div className="mt-3 flex flex-wrap items-center gap-3">
        <Button onClick={() => setRotation((r) => (r + 90) % 360)}>
          <RotateCw className="size-4" /> Rotate
        </Button>
        <label className="flex items-center gap-2">
          Zoom
          <input type="range" min={1} max={4} step={0.05} value={zoom} onChange={(e) => setZoom(Number(e.target.value))} />
        </label>
      </div>
    </Modal>
  );
}
