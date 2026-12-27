// Never runs. If the app starts asking something new of the Rust side, type-checking fails here until
// the demo can answer it too.

import * as demo from './ipc'
import type * as real from '../src/lib/ipc'

demo satisfies typeof real
