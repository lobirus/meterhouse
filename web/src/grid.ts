import { count, dateTime, exactMoney, money, number, percent, seconds } from './format'

export type Value = string | number | null
/** `money` is in billionths of a dollar and `time` in milliseconds. */
export type Type = 'text' | 'number' | 'count' | 'money' | 'price' | 'percent' | 'change' | 'time' | 'date'

export interface Column<R> {
  id: string
  title: string
  value: (row: R) => Value
  type?: Type
  width?: number
  hidden?: boolean
  /** Offers the column as a filter. */
  filter?: boolean
  /** Shows a total under the column. */
  total?: boolean
}

export interface Option { value: string; title?: string; count?: number }
export interface Field {
  id: string
  title: string
  /** The values to choose from. Without them, people type the smallest number to show. */
  options?: () => Option[] | Promise<Option[]>
  unit?: string
}

export const isNumber = (c: { type?: Type }) => !!c.type && !['text', 'date'].includes(c.type)

const formats: Record<Type, (v: never) => string> = { text: String, number, count, money, price: exactMoney, percent, change: (n: number) => (n > 0 ? '+' : '') + percent(n), time: seconds, date: dateTime }
export const show = (type: Type | undefined, value: Value) =>
  value === null || value === '' ? '–' : formats[type ?? 'text'](value as never)

export function compare(a: Value, b: Value): number {
  if (a === null || b === null) return 0
  return typeof a === 'number' && typeof b === 'number' ? a - b : String(a).localeCompare(String(b), 'en', { numeric: true })
}

/** What spreadsheets should calculate with: dollars, seconds and real dates. */
function plain(type: Type | undefined, value: Value): Value | Date {
  if (value === null) return null
  if (type === 'money' || type === 'price') return Number(value) / 1e9
  if (type === 'time') return Number(value) / 1000
  return type === 'date' ? new Date(value) : value
}
const heading = (c: Column<never>) => c.title + (c.type === 'time' ? ' (s)' : ['money', 'price'].includes(c.type!) ? ' (USD)' : '')

export async function csv<R>(columns: Column<R>[], pages: AsyncIterable<R[]>): Promise<Blob> {
  const quote = (text: string) => (/[",\r\n]/.test(text) ? `"${text.replaceAll('"', '""')}"` : text)
  const cell = (v: Value | Date) => {
    if (v instanceof Date) return v.toISOString()
    // Spreadsheets would run text that looks like a formula.
    return typeof v === 'string' ? quote(/^[=+\-@\t\r]/.test(v) ? `'${v}` : v) : String(v ?? '')
  }
  // Excel needs the first character to notice that this is UTF-8.
  const parts = ['﻿' + columns.map((c) => quote(heading(c as never))).join(',') + '\r\n']
  for await (const rows of pages) parts.push(rows.map((r) => columns.map((c) => cell(plain(c.type, c.value(r)))).join(',') + '\r\n').join(''))
  return new Blob(parts, { type: 'text/csv;charset=utf-8' })
}

/** An Excel file is a zip of XML files. This writes the few that Excel needs, page by page. */
export async function xlsx<R>(name: string, columns: Column<R>[], pages: AsyncIterable<R[]>): Promise<Blob> {
  const escape = (text: string) => text.replace(/[\u0000-\u0008\u000b\u000c\u000e-\u001f]/g, '').replace(/[&<>"]/g, (c) => `&#${c.charCodeAt(0)};`)
  const styles: Partial<Record<Type, number>> = { number: 2, count: 2, money: 3, price: 3, percent: 4, change: 4, date: 5 }
  const text = (t: string, style = 0) => `<c t="inlineStr" s="${style}"><is><t xml:space="preserve">${escape(t.slice(0, 32767))}</t></is></c>`
  const cell = (c: Column<R>, row: R) => {
    const v = plain(c.type, c.value(row))
    if (v === null) return '<c/>'
    if (typeof v === 'string') return text(v)
    // Excel counts days since 1900, in local time.
    const n = v instanceof Date ? (v.getTime() - v.getTimezoneOffset() * 60_000) / 864e5 + 25569 : v
    return `<c s="${styles[c.type!] ?? 0}"><v>${n}</v></c>`
  }
  const last = (i: number): string => (i < 26 ? '' : last(Math.floor(i / 26) - 1)) + String.fromCharCode(65 + (i % 26))
  async function* sheet() {
    yield `${XML}<worksheet ${MAIN}><sheetViews><sheetView workbookViewId="0"><pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/></sheetView></sheetViews><cols>`
    yield columns.map((c, i) => `<col min="${i + 1}" max="${i + 1}" width="${Math.round((c.width ?? 140) / 6.5)}" customWidth="1"/>`).join('')
    yield `</cols><sheetData><row>${columns.map((c) => text(heading(c as never), 1)).join('')}</row>`
    let rows = 1
    for await (const page of pages) {
      rows += page.length
      if (rows > 1_048_576) throw new Error('Excel files hold 1,048,575 rows. Export to CSV instead')
      yield page.map((r) => `<row>${columns.map((c) => cell(c, r)).join('')}</row>`).join('')
    }
    yield `</sheetData><autoFilter ref="A1:${last(columns.length - 1)}${rows}"/></worksheet>`
  }
  const type = 'application/vnd.openxmlformats-officedocument.spreadsheetml'
  const link = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships'
  const links = (...list: string[][]) =>
    `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">${list.map(([kind, file], i) => `<Relationship Id="r${i + 1}" Type="${link}/${kind}" Target="${file}"/>`).join('')}</Relationships>`
  return zip({
    '[Content_Types].xml': `${XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/xl/workbook.xml" ContentType="${type}.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="${type}.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="${type}.styles+xml"/></Types>`,
    '_rels/.rels': links(['officeDocument', 'xl/workbook.xml']),
    'xl/workbook.xml': `${XML}<workbook ${MAIN} xmlns:r="${link}"><sheets><sheet name="${escape(name.slice(0, 31))}" sheetId="1" r:id="r1"/></sheets></workbook>`,
    'xl/_rels/workbook.xml.rels': links(['worksheet', 'worksheets/sheet1.xml'], ['styles', 'styles.xml']),
    'xl/styles.xml': `${XML}<styleSheet ${MAIN}><numFmts count="2"><numFmt numFmtId="164" formatCode="&quot;$&quot;#,##0.00####"/><numFmt numFmtId="165" formatCode="yyyy\\-mm\\-dd\\ hh:mm:ss"/></numFmts><fonts count="2"><font><sz val="11"/><name val="Calibri"/></font><font><b/><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf/></cellStyleXfs><cellXfs count="6"><xf/><xf fontId="1" applyFont="1"/>${[3, 164, 10, 165].map((n) => `<xf numFmtId="${n}" applyNumberFormat="1"/>`).join('')}</cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>`,
    'xl/worksheets/sheet1.xml': sheet(),
  })
}
const XML = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
const MAIN = 'xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"'

const crcTable = Uint32Array.from({ length: 256 }, (_, n) => {
  for (let k = 0; k < 8; k++) n = n & 1 ? 0xedb88320 ^ (n >>> 1) : n >>> 1
  return n
})

async function zip(files: Record<string, string | AsyncIterable<string>>): Promise<Blob> {
  const encoder = new TextEncoder()
  const parts: BlobPart[] = []
  const index: BlobPart[] = []
  let [at, indexSize] = [0, 0]
  for (const [name, content] of Object.entries(files)) {
    const packer = new CompressionStream('deflate-raw')
    const packed = new Response(packer.readable).blob()
    const writer = packer.writable.getWriter()
    let [crc, size] = [-1, 0]
    for await (const chunk of typeof content === 'string' ? [content] : content) {
      const bytes = encoder.encode(chunk)
      for (const byte of bytes) crc = crcTable[(crc ^ byte) & 255]! ^ (crc >>> 8)
      size += bytes.length
      await writer.write(bytes)
    }
    await writer.close()
    const body = await packed
    const path = encoder.encode(name)
    // Version 2.0, UTF-8 names, deflate, 1 January 2020, then checksum, sizes and the length of the name.
    const about = new DataView(new ArrayBuffer(26))
    ;[20, 0x800, 8, 0, 0x5021].forEach((n, i) => about.setUint16(i * 2, n, true))
    ;[~crc >>> 0, body.size, size].forEach((n, i) => about.setUint32(10 + i * 4, n, true))
    about.setUint16(22, path.length, true)
    parts.push(numbers(0x04034b50), about.buffer, path, body)
    index.push(numbers(0x02014b50), new Uint8Array([20, 0]), about.buffer, new Uint8Array(10), numbers(at), path)
    at += 30 + path.length + body.size
    indexSize += 46 + path.length
  }
  const files16 = new Uint16Array([0, 0, Object.keys(files).length, Object.keys(files).length])
  return new Blob([...parts, ...index, numbers(0x06054b50), files16, numbers(indexSize, at), new Uint8Array(2)], {
    type: 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet',
  })
}
const numbers = (...list: number[]) => new Uint32Array(list)
