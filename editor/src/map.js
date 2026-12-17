// Map view for Bases: Leaflet plus its stylesheet, loaded only when a map view opens.
import L from 'leaflet';
import css from 'leaflet/dist/leaflet.css';

let styled = false;
export function ensureStyle() {
  if (styled) return; styled = true;
  const s = document.createElement('style'); s.id = 'rv-leaflet-css'; s.textContent = css; document.head.appendChild(s);
}
export { L };
