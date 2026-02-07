## How to Install

[This it to be user documentation. This is not yet complete, in a
sense it is just a place holder. I reminder that installation is
needed. A place to start collecting reminders.]

Bits that will be needed for real installation:

- All the stuff represented in the `data/debug_filesystems` needs to
  exist on both real servers.
- Postfix needs to be configured on both servers to deliver the
  special e-mails to the program.
- The program needs to be set up to be be run as a daemon on both
  servers.
- Real mTLS ertificates need to be created and appropriately installed
  on both servers.
- Router/NAT forwarding needs to be configured so that the two copies
  of this software can reach each other.
  
This file needs to be extended and fleshed out as we get closer to
having built this thing.
