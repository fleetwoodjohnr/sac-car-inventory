// Read a VIN with the camera or from a photo. Phones with the browser's barcode reader scan the
// door-jamb or windshield barcode live; everywhere else a still picture goes to the server, which
// reads barcodes and printed text (check digits are verified there).

import { useEffect, useRef, useState } from "react";
import { Camera, ImageUp, X } from "lucide-react";
import { api } from "./api";
import { Button, Notice, errText } from "./ui";

type ScanResult = { vins: { vin: string; from: string; corrected: string | null }[]; barcodes: string[]; text: string[]; ocr: boolean };

declare global {
  interface Window {
    BarcodeDetector?: new (o?: { formats: string[] }) => { detect: (s: CanvasImageSource) => Promise<{ rawValue: string }[]> };
  }
}

const VIN_RE = /^[A-HJ-NPR-Z0-9]{17}$/;
const cleanVin = (s: string) => s.toUpperCase().replace(/^I/, "").replace(/[^A-Z0-9]/g, "");

async function scanBlob(blob: Blob): Promise<ScanResult> {
  const fd = new FormData();
  fd.append("file", blob, "scan.jpg");
  return api<ScanResult>("/api/scan", { form: fd });
}

export function VinScanner({ onVin, onClose }: { onVin: (vin: string) => void; onClose: () => void }) {
  const video = useRef<HTMLVideoElement>(null);
  const [stream, setStream] = useState<MediaStream | null>(null);
  const [msg, setMsg] = useState("");
  const [busy, setBusy] = useState(false);
  const [found, setFound] = useState<ScanResult | null>(null);
  const live = typeof window !== "undefined" && !!window.BarcodeDetector;
  const cameraOk = typeof navigator !== "undefined" && !!navigator.mediaDevices?.getUserMedia && window.isSecureContext;

  useEffect(() => {
    if (!cameraOk) return;
    let s: MediaStream | null = null;
    let stop = false;
    navigator.mediaDevices
      .getUserMedia({ video: { facingMode: { ideal: "environment" }, width: { ideal: 1920 } }, audio: false })
      .then((m) => {
        if (stop) return m.getTracks().forEach((t) => t.stop());
        s = m;
        setStream(m);
        if (video.current) {
          video.current.srcObject = m;
          void video.current.play();
        }
      })
      .catch(() => setMsg("The camera isn't available. Take or choose a photo instead."));
    return () => {
      stop = true;
      s?.getTracks().forEach((t) => t.stop());
    };
  }, [cameraOk]);

  // Live barcode reading where the browser supports it.
  useEffect(() => {
    if (!stream || !live || !window.BarcodeDetector) return;
    const det = new window.BarcodeDetector({ formats: ["code_39", "code_128", "data_matrix", "qr_code", "pdf417"] });
    let alive = true;
    const tick = async () => {
      if (!alive || !video.current || video.current.readyState < 2) return;
      try {
        for (const c of await det.detect(video.current)) {
          const v = cleanVin(c.rawValue);
          if (VIN_RE.test(v)) {
            alive = false;
            onVin(v);
            return;
          }
        }
      } catch {
        /* keep trying */
      }
    };
    const id = setInterval(tick, 350);
    return () => {
      alive = false;
      clearInterval(id);
    };
  }, [stream, live, onVin]);

  const send = async (blob: Blob) => {
    setBusy(true);
    setMsg("");
    try {
      const r = await scanBlob(blob);
      // The server returns only VINs whose check digit is right.
      if (r.vins.length === 1 && !r.vins[0].corrected) onVin(r.vins[0].vin);
      else if (r.vins.length) setFound(r);
      else setMsg(r.ocr ? "No VIN found. Get closer, hold steady, and make sure the whole VIN is sharp and well lit." : "No VIN barcode found. Aim at the barcode on the door jamb or windshield sticker.");
    } catch (e) {
      setMsg(errText(e));
    } finally {
      setBusy(false);
    }
  };
  const capture = () => {
    const v = video.current;
    if (!v) return;
    const c = document.createElement("canvas");
    c.width = v.videoWidth;
    c.height = v.videoHeight;
    c.getContext("2d")?.drawImage(v, 0, 0);
    c.toBlob((b) => b && send(b), "image/jpeg", 0.92);
  };

  return (
    <div className="flex flex-col gap-3">
      {cameraOk && !msg.startsWith("The camera") ? (
        <div className="relative overflow-hidden rounded-lg bg-black">
          <video ref={video} playsInline muted className="aspect-video w-full object-cover" />
          <div className="pointer-events-none absolute inset-x-6 top-1/2 h-16 -translate-y-1/2 rounded-md border-2 border-white/80" aria-hidden />
          <p className="absolute inset-x-0 bottom-2 text-center text-[13px] text-white drop-shadow">{live ? "Point at the VIN barcode. It reads automatically." : "Fill the box with the VIN, then press Capture."}</p>
        </div>
      ) : (
        <Notice>
          {!window.isSecureContext && <>Live camera scanning needs the secure (https) address: <a className="font-medium underline" href="/phone-setup">set it up</a>. </>}
          Take a photo of the VIN barcode or the printed VIN instead.
        </Notice>
      )}
      {msg && <Notice tone="warn">{msg}</Notice>}
      {found && (
        <div className="flex flex-col gap-1">
          <p className="font-medium">Which VIN?</p>
          {found.vins.map((v) => (
            <Button key={v.vin + v.from} onClick={() => onVin(v.vin)} className="justify-between font-mono">
              {v.vin} <span className="font-sans text-[12px] text-text-3">{v.corrected ? `corrected: ${v.corrected}` : v.from === "barcode" ? "from barcode" : "from printed text"}</span>
            </Button>
          ))}
        </div>
      )}
      <div className="flex flex-wrap gap-2">
        {stream && (
          <Button variant="primary" busy={busy} onClick={capture}>
            <Camera className="size-4" /> Capture
          </Button>
        )}
        <label className="inline-flex h-10 cursor-pointer items-center gap-1.5 rounded-lg border border-border-strong bg-panel px-3.5 font-medium hover:bg-hover">
          <ImageUp className="size-4" /> {busy ? "Reading…" : "Take or choose photo"}
          <input
            type="file"
            accept="image/*"
            capture="environment"
            className="sr-only"
            onChange={(e) => {
              const f = e.target.files?.[0];
              if (f) void send(f);
              e.target.value = "";
            }}
          />
        </label>
        <Button variant="ghost" onClick={onClose}>
          <X className="size-4" /> Close
        </Button>
      </div>
    </div>
  );
}
