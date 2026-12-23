use binrw::binrw;

#[binrw]
#[brw(little)]
pub(super) struct Entry {
    /// Index into the resource's dependency list.
    pub ref_index: u32,
    pub tag_hash: u32,
}

#[binrw]
#[brw(little)]
pub(super) struct Ditl {
    #[br(temp)]
    #[bw(calc = entries.len() as u32)]
    count: u32,
    #[br(count = count)]
    pub entries: Vec<Entry>,
}
