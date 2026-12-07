/** 한 자리 수를 두 자리로 채운다. `7` → "07". */
export const pad2 = (value: number): string => String(value).padStart(2, '0')
