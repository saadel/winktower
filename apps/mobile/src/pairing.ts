// Shared v1 QR pairing URI parser matching crates/tower-core/src/pairing.rs.

export type ParsedPairUri =
  | {
      version: 1;
      name: string;
      ts?: string;
      lan?: string;
      tok: string;
      fp?: string;
    }
  | {
      version: 0;
      url: string;
      code: string;
    };

const normalizeFp = (fp: string) => fp.replace(/[:\s]/g, '').toLowerCase();

export function parsePairUri(input: string): ParsedPairUri | null {
  const s = input.trim();
  const qIdx = s.indexOf('?');
  if (qIdx === -1) return null;
  const prefix = s.slice(0, qIdx).toLowerCase();
  if (prefix !== 'winktower://pair' && prefix !== 'winktower://pair/') return null;

  const params = new URLSearchParams(s.slice(qIdx + 1));

  // Legacy v0 format: winktower://pair?code=123456&url=https://...
  const code = params.get('code')?.trim();
  const url = params.get('url')?.trim();
  if (code && url && !params.get('tok')) {
    return { version: 0, url, code };
  }

  const v = params.get('v') ?? '1';
  if (v !== '1') return null;

  const tok = params.get('tok')?.trim();
  const ts = params.get('ts')?.trim() || undefined;
  const lan = params.get('lan')?.trim() || undefined;
  const fpRaw = params.get('fp')?.trim();
  const fp = fpRaw ? normalizeFp(fpRaw) : undefined;
  const name = params.get('name')?.trim() || 'Computer';

  if (!tok || (!ts && !lan)) return null;
  if (fp && !/^[0-9a-f]{64}$/.test(fp)) return null;

  return { version: 1, name, ts, lan, tok, fp };
}
