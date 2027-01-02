import type { Application } from '../jobs/model'
import './mail.css'

/** 메일이 어느 지원 것인지 고르는 칸. */
export function ApplicationPicker({ label, applications, onPick }: { label: string; applications: Application[]; onPick: (id: number) => void }) {
  return (
    <select className="ml-pick" aria-label={label} value="" onChange={(event) => event.target.value && onPick(Number(event.target.value))}>
      <option value="">{label}</option>
      {applications
        .filter((item) => item.status !== 'candidate')
        .map((item) => (
          <option key={item.id} value={item.id}>
            {item.company}
            {item.title ? ` · ${item.title}` : ''}
          </option>
        ))}
    </select>
  )
}
