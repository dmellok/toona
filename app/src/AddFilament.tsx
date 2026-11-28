import { useState } from "react";
import type { OwnFilament } from "./api";

interface Props {
  /** Materials the catalogue uses, most common first. */
  materials: string[];
  /** What was being searched for, as a first guess at the name. */
  start: string;
  /** Saves it. Rejects with a sentence to show if it can't be saved. */
  save: (filament: OwnFilament) => Promise<void>;
  close: () => void;
}

const number = (text: string): number | null => {
  const value = Number(text.replace(",", "."));
  return text.trim() === "" || !Number.isFinite(value) ? null : value;
};

/** The form for a filament the catalogue lacks: what a spool's label and data sheet say. */
export function AddFilament({ materials, start, save, close }: Props) {
  const [brand, setBrand] = useState("");
  const [material, setMaterial] = useState("");
  const [name, setName] = useState(start);
  const [colour, setColour] = useState("");
  const [hex, setHex] = useState("#888888");
  const [hexSet, setHexSet] = useState(false);
  const [nozzleMin, setNozzleMin] = useState("");
  const [nozzleMax, setNozzleMax] = useState("");
  const [bedMin, setBedMin] = useState("");
  const [bedMax, setBedMax] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  const submit = (event: React.FormEvent) => {
    event.preventDefault();
    setSaving(true);
    setProblem(null);
    save({
      brand,
      material,
      name,
      nozzle_min: number(nozzleMin),
      nozzle_max: number(nozzleMax),
      bed_min: number(bedMin),
      bed_max: number(bedMax),
      density: null,
      max_volumetric_speed: null,
      colours: colour.trim() || hexSet ? [{ name: colour.trim(), hex: hexSet ? hex : null }] : [],
    }).catch((error: { message?: string }) => {
      setProblem(error?.message ?? "It could not be saved.");
      setSaving(false);
    });
  };

  const temperature = (label: string, value: string, set: (text: string) => void, placeholder: string) => (
    <label>
      <span>{label}</span>
      <input type="text" inputMode="decimal" value={value} placeholder={placeholder} onChange={(event) => set(event.target.value)} />
    </label>
  );

  return (
    <form className="add-filament" onSubmit={submit}>
      <h2 id="sheet-title">Add a filament</h2>
      <p>
        For one the catalogue doesn't have. Copy what the spool's label or the maker's data sheet says. It is kept on
        this computer; you can offer it to everyone afterwards.
      </p>
      <div className="add-row">
        <label className="grow">
          <span>Brand</span>
          <input type="text" value={brand} maxLength={60} required autoFocus placeholder="eSUN" onChange={(event) => setBrand(event.target.value)} />
        </label>
        <label>
          <span>Material</span>
          <select value={material} required onChange={(event) => setMaterial(event.target.value)}>
            <option value="">Choose</option>
            {materials.map((each) => (
              <option key={each} value={each}>
                {each}
              </option>
            ))}
          </select>
        </label>
      </div>
      <label>
        <span>Name, as on the label</span>
        <input type="text" value={name} maxLength={80} required placeholder="PLA+ HS" onChange={(event) => setName(event.target.value)} />
      </label>
      <div className="add-row">
        <label className="grow">
          <span>Colour</span>
          <input type="text" value={colour} maxLength={60} placeholder="Black" onChange={(event) => setColour(event.target.value)} />
        </label>
        <label>
          <span>Shade</span>
          <input
            type="color"
            value={hex}
            aria-label="Colour shade"
            onChange={(event) => {
              setHex(event.target.value);
              setHexSet(true);
            }}
          />
        </label>
      </div>
      <div className="add-row">
        {temperature("Nozzle from °C", nozzleMin, setNozzleMin, "200")}
        {temperature("Nozzle to °C", nozzleMax, setNozzleMax, "230")}
        {temperature("Bed from °C", bedMin, setBedMin, "50")}
        {temperature("Bed to °C", bedMax, setBedMax, "65")}
      </div>
      <p className="add-hint">Temperatures can be left out. Toona then keeps the ones from the slicer's own profile for that material.</p>
      {problem && (
        <p className="add-problem" role="alert">
          {problem}
        </p>
      )}
      <div className="sheet-buttons">
        <button type="button" onClick={close}>
          Cancel
        </button>
        <button type="submit" className="go" disabled={saving}>
          Add filament
        </button>
      </div>
    </form>
  );
}
